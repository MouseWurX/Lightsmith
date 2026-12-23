// The set-ups after a download (engines.js `after`): once uv is in Bob's audio-workshop folder, the engine it came for
// is set up with it. Part of the cut-over group "model-writes", like every engine install (engine_install.rs).
//
//   audio       audio.js setupWorkshop: ACE-Step 1.5's code at its pinned commit (a zip from GitHub, unpacked by
//               zip.rs), `uv sync` for music, a private Python with PyTorch and AudioLDM 2 for sound effects
//   kokoro      audio.js setupVoice('kokoro'): a private Python with kokoro-onnx
//   chatterbox  audio.js setupVoice('chatterbox'): a private Python with PyTorch and Chatterbox
//   model3d     model3d.js setupModel3d: a private Python 3.12, PyTorch for CUDA 12.8, the add-on wheels from Bob's own
//               release (each sha256-checked), TRELLIS.2's code at its pinned commit, and the weights (Bob's runner)
//
// Each first finds a Python 3.12 or 3.11 on the computer (findSystemPython), or gets Bob's own (getOwnPython: `uv
// python install` on Mac and Linux, the Python Software Foundation's signed package from NuGet on Windows). What the
// audio set-ups made is noted in audio-workshop/ready.json, the 3D workshop's in 3d-workshop/ready.json.
//
// uv and Python run through `Outside::stream` (runner.rs stream), which reports their output as it comes and has no
// time limit, so tests pass a fake and nothing real runs. Downloads go through `Fetch` with a connect timeout, the
// two-minute quiet guard and Pause or Cancel, never a whole-request timeout.

use crate::engine_install::{grab_from, open_follow, Job};
use crate::js::{self, get, truthy};
use crate::runner::StreamRun;
use crate::shop::{self, Quiet};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

type Res<T> = Result<T, String>;

fn agent_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["agentDir"].as_str().unwrap_or(""))
}

fn rm(p: &Path) {
    let _ = match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(_) => Ok(()),
    };
}

fn plus(p: &Path, more: &str) -> PathBuf {
    let mut o = p.as_os_str().to_owned();
    o.push(more);
    PathBuf::from(o)
}

fn now_iso() -> String {
    js::iso_time(js::now_ms())
}

fn set_pub(job: &Job, f: impl FnOnce(&mut Value)) {
    f(&mut job.pubv.lock().unwrap());
}

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).expect("a fixed pattern")
}

/// fs.readdirSync: names sorted (Node's order is the file system's).
fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// path.basename.
fn base_name(p: &str) -> String {
    p.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("").to_string()
}

// ---------------------------------------------------------------- folders (audio.js, model3d.js)

pub fn workshop_dir(cfg: &Value) -> PathBuf {
    agent_dir(cfg).join("audio-workshop")
}

fn uv_exe(job: &Job) -> PathBuf {
    workshop_dir(job.cfg).join(job.m.exe_name("uv"))
}

fn ace_dir(cfg: &Value) -> PathBuf {
    workshop_dir(cfg).join("ace-step-1.5")
}

fn marker(cfg: &Value) -> PathBuf {
    workshop_dir(cfg).join("ready.json")
}

fn venv_python(job: &Job, dir: &Path) -> PathBuf {
    crate::setup::venv_python(job.m, dir)
}

/// pythonExe: cfg.audio.python, else the sound effects' private Python.
fn python_exe(job: &Job, cfg: &Value) -> String {
    match cfg["audio"].get("python").filter(|v| truthy(Some(v))) {
        Some(p) => js::string(Some(p)),
        None => js::ps(&venv_python(job, &workshop_dir(cfg).join("venv"))),
    }
}

/// voicePython: cfg.audio.voicePython[which], else the voice's own private Python.
fn voice_python(job: &Job, cfg: &Value, which: &str) -> String {
    match js::at(cfg, &["audio", "voicePython", which]).filter(|v| truthy(Some(v))) {
        Some(p) => js::string(Some(p)),
        None => js::ps(&venv_python(job, &workshop_dir(cfg).join(format!("venv-{which}")))),
    }
}

pub fn own_python_dir(cfg: &Value) -> PathBuf {
    agent_dir(cfg).join("python")
}

/// ownPythonExe: Windows' python.exe in Bob's python folder; elsewhere the newest cpython-3.12.* uv put there.
pub fn own_python_exe(cfg: &Value, os: &str) -> Option<PathBuf> {
    let dir = own_python_dir(cfg);
    if os == "win" {
        return Some(dir.join("python.exe"));
    }
    let d = names(&dir).into_iter().filter(|x| x.starts_with("cpython-3.12.")).max()?;
    Some(dir.join(d).join("bin").join("python3.12"))
}

/// savedPython: the Python the set-up found (cfg.audio.systemPython), else the one ready.json names.
fn saved_python(cfg: &Value) -> Option<String> {
    if let Some(p) = cfg["audio"].get("systemPython").filter(|v| truthy(Some(v))) {
        return Some(js::string(Some(p)));
    }
    js::read_json_strict(&marker(cfg)).and_then(|m| m.get("python").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))))
}

/// uvEnv: uv uses only the computer's own signed Python on Windows (the one uv downloads is unsigned, and Smart App
/// Control blocks it), never downloads one by itself, and may use Bob's own on Mac and Linux.
fn uv_env(job: &Job, cfg: &Value) -> Vec<(String, String)> {
    uv_env_of(cfg, job.m.os())
}

/// uvEnv for a system named by its os ("win", "mac", "linux"): the music engine's start (agent/making.rs) uses it too.
pub(crate) fn uv_env_of(cfg: &Value, os: &str) -> Vec<(String, String)> {
    let py = saved_python(cfg);
    let own_dir = js::ps(&own_python_dir(cfg));
    let own_uv = os != "win" && truthy(get(cfg, "agentDir")) && py.as_deref().is_some_and(|p| !p.is_empty() && p.starts_with(&own_dir));
    let mut v = vec![
        ("UV_CACHE_DIR".to_string(), js::ps(&workshop_dir(cfg).join("cache"))),
        ("UV_PYTHON_PREFERENCE".into(), if own_uv { "managed" } else { "only-system" }.into()),
        ("UV_PYTHON_DOWNLOADS".into(), "never".into()),
    ];
    if own_uv {
        v.push(("UV_PYTHON_INSTALL_DIR".into(), own_dir));
    }
    if let Some(p) = py.filter(|p| !p.is_empty()) {
        v.push(("UV_PYTHON".into(), p));
    }
    v
}

// ---------------------------------------------------------------- running uv and Python

/// How a run went wrong: Node's message, and what the program printed last (the 3D workshop's runProg keeps it, to
/// tell a gated model from the rest).
struct Failed {
    message: String,
    tail: Option<String>,
}

impl From<Failed> for String {
    fn from(f: Failed) -> String {
        f.message
    }
}

/// audio.js run and model3d.js runProg: the program's output split into trimmed lines as each piece comes (a line
/// cut between two pieces counts as two, as in Node), the last `keep` characters of it kept, the last `show` of
/// those in the message when it fails. Its environment is Bob's own with `env` on top.
#[allow(clippy::too_many_arguments)]
fn run_prog(job: &Job, exe: &str, args: &[String], cwd: Option<&Path>, env: &[(String, String)], input: &[u8], keep: usize, show: usize, on_line: &mut dyn FnMut(&str)) -> Result<String, Failed> {
    let mut all: BTreeMap<String, String> = job.m.env.clone();
    for (k, v) in env {
        all.insert(k.clone(), v.clone());
    }
    let base = base_name(exe);
    let run = StreamRun { cwd, env: &all, input, cut: job.cut, keep };
    static LINES: OnceLock<regex::Regex> = OnceLock::new();
    let lines = LINES.get_or_init(|| re(r"\r?\n|\r"));
    let r = job.outside.stream(exe, args, &run, &mut |t: &str| {
        for l in lines.split(t) {
            let l = l.trim();
            if !l.is_empty() {
                on_line(l);
            }
        }
    });
    let r = r.map_err(|e| Failed { message: format!("Couldn't start {base} ({e})."), tail: None })?;
    if job.cut.is_cut() {
        return Err(Failed { message: "Stopped.".into(), tail: None });
    }
    if r.code != Some(0) {
        let code = r.code.map_or("null".to_string(), |c| c.to_string());
        return Err(Failed { message: format!("{base} failed (code {code}): {}", crate::runner::tail(&r.tail, show)), tail: Some(r.tail) });
    }
    Ok(r.tail)
}

/// audio.js run with no options: Bob's own folder and environment.
fn run_plain(job: &Job, exe: &str, args: &[String]) -> Result<String, Failed> {
    run_prog(job, exe, args, None, &[], b"", 3000, 400, &mut |_| {})
}

/// uv's progress lines ("Downloading torch (2.4GiB)", "Prepared 12 packages") shown as they come.
fn uv_detail<'a>(job: &'a Job<'a>) -> impl FnMut(&str) + 'a {
    static SHOWN: OnceLock<regex::Regex> = OnceLock::new();
    let shown = SHOWN.get_or_init(|| re(r"^(Downloading|Downloaded|Prepared|Installed|Resolved|Building|Built)\b"));
    move |l: &str| {
        if shown.is_match(l) {
            set_pub(job, |p| p["detail"] = json!(js::slice(l, 120)));
            (job.tick)();
        }
    }
}

// ---------------------------------------------------------------- finding a Python, or getting Bob's own

/// unixPythonGuesses: Python 3.12 or 3.11 from python.org, Homebrew or the system, in the usual places.
pub fn unix_python_guesses(os: &str) -> Vec<String> {
    ["3.12", "3.11"]
        .iter()
        .flat_map(|v| {
            if os == "mac" {
                vec![format!("/Library/Frameworks/Python.framework/Versions/{v}/bin/python{v}"), format!("/opt/homebrew/bin/python{v}"), format!("/usr/local/bin/python{v}")]
            } else {
                vec![format!("/usr/bin/python{v}"), format!("/usr/local/bin/python{v}")]
            }
        })
        .collect()
}

/// byVersion: oldest first by minor then patch (an older interpreter has had more time to earn Smart App Control's
/// trust).
fn by_version(a: &str, b: &str) -> std::cmp::Ordering {
    static V: OnceLock<regex::Regex> = OnceLock::new();
    let v = V.get_or_init(|| re(r"cpython-(\d+)\.(\d+)\.(\d+)"));
    let parts = |d: &str| v.captures(d).map(|c| (c[2].parse::<f64>().unwrap_or(f64::NAN), c[3].parse::<f64>().unwrap_or(f64::NAN)));
    let (Some(x), Some(y)) = (parts(a), parts(b)) else { return std::cmp::Ordering::Equal };
    let d = if x.0 - y.0 != 0.0 { x.0 - y.0 } else { x.1 - y.1 };
    d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
}

/// findSystemPython: Python 3.12 or 3.11 installed the normal way, or one Bob fetched for himself earlier. Places on
/// the computer outside Bob's folders are asked through the Machine (`outside_exists`).
fn find_system_python(job: &Job, cfg: &Value) -> Option<String> {
    let m = job.m;
    if let Some(p) = cfg["audio"].get("systemPython").filter(|v| truthy(Some(v))) {
        let p = js::string(Some(p));
        if js::exists(Path::new(&p)) {
            return Some(p);
        }
    }
    if truthy(get(cfg, "agentDir")) {
        if let Some(own) = own_python_exe(cfg, m.os()).filter(|p| js::exists(p)) {
            return Some(js::ps(&own));
        }
    }
    if m.os() != "win" {
        return unix_python_guesses(m.os()).into_iter().find(|g| (m.outside_exists)(Path::new(g)));
    }
    for v in ["3.12", "3.11"] {
        if let Ok(out) = run_plain(job, "py", &[format!("-{v}"), "-c".into(), "import sys; print(sys.executable)".into()]) {
            let exe = out.trim().split('\n').map(|l| l.trim_end_matches('\r')).next_back().unwrap_or("").to_string();
            if !exe.is_empty() && (m.outside_exists)(Path::new(&exe)) {
                return Some(exe);
            }
        }
    }
    // A Python uv fetched earlier (for Open WebUI, say) that Windows has learned to trust.
    if let Some(appdata) = m.env("APPDATA").filter(|a| !a.is_empty()) {
        let uv_py = Path::new(appdata).join("uv").join("python");
        let pick = re(r"^cpython-3\.1[12]\.\d+-windows-x86_64");
        let mut dirs: Vec<String> = names(&uv_py).into_iter().filter(|d| pick.is_match(d)).collect();
        dirs.sort_by(|a, b| by_version(a, b));
        for d in dirs {
            let exe = uv_py.join(d).join("python.exe");
            if js::exists(&exe) {
                return Some(js::ps(&exe));
            }
        }
    }
    let local = PathBuf::from(m.env("LOCALAPPDATA").unwrap_or(""));
    let pf = PathBuf::from(m.env("ProgramFiles").filter(|p| !p.is_empty()).unwrap_or("C:\\Program Files"));
    ["Python312", "Python311"].iter().flat_map(|d| [local.join("Programs").join("Python").join(d).join("python.exe"), pf.join(d).join("python.exe")]).find(|g| (m.outside_exists)(g)).map(|g| js::ps(&g))
}

/// nugetAllowed: Bob's own Python on Windows comes only from NuGet.
fn nuget_allowed(u: &str) -> bool {
    shop::url_parts(u).is_some_and(|(scheme, host, _)| scheme == "https" && shop::host_name(&host) == "api.nuget.org")
}

/// getOwnPython: Bob's own Python 3.12, kept in his folder only (nothing installed for the rest of the computer, no
/// admin rights needed).
fn get_own_python(job: &Job, cfg: &Value) -> Res<String> {
    let os = job.m.os();
    if let Some(have) = own_python_exe(cfg, os).filter(|p| js::exists(p)) {
        return Ok(js::ps(&have));
    }
    let own = &job.pins["audio"]["ownPython"];
    let version = js::string(get(own, "version"));
    let dir = own_python_dir(cfg);
    std::fs::create_dir_all(agent_dir(cfg)).map_err(|e| e.to_string())?;
    if os != "win" {
        set_pub(job, |p| p["file"] = json!(format!("Getting Bob's own Python {version}")));
        (job.tick)();
        let env = vec![("UV_PYTHON_INSTALL_DIR".to_string(), js::ps(&dir)), ("UV_PYTHON_DOWNLOADS".into(), "automatic".into()), ("UV_CACHE_DIR".into(), js::ps(&workshop_dir(cfg).join("cache")))];
        let mut detail = |l: &str| {
            set_pub(job, |p| p["detail"] = json!(js::slice(l, 120)));
            (job.tick)();
        };
        run_prog(job, &js::ps(&uv_exe(job)), &["python".into(), "install".into(), version.clone()], Some(&workshop_dir(cfg)), &env, b"", 3000, 400, &mut detail)?;
        return match own_python_exe(cfg, os).filter(|p| js::exists(p)) {
            Some(exe) => Ok(js::ps(&exe)),
            None => Err("uv said it got Python, but I can't find it in my folder. Press Try again.".into()),
        };
    }
    let url = js::string(get(own, "url"));
    if !nuget_allowed(&url) {
        return Err("That Python download isn't from where it should be. Stopped.".into());
    }
    set_pub(job, |p| {
        p["file"] = json!(format!("Python {version} (signed by the Python Software Foundation)"));
        p["phase"] = json!("downloading");
    });
    (job.tick)();
    let cut = shop::child_cut(job.cut);
    let q = Quiet::new(cut.clone(), shop::QUIET);
    let (mut res, final_url) = open_follow(job.fetch, &url, &[("user-agent".into(), "Bob".into())], &cut)?;
    if !(200..300).contains(&res.status) {
        return Err(format!("The Python download failed ({}). Press Try again.", res.status));
    }
    if !nuget_allowed(&final_url) {
        return Err("The Python download was redirected somewhere I don't trust. Stopped.".into());
    }
    let part = agent_dir(cfg).join("python.nupkg.part");
    let mut hash = crate::hash::Sha256::default();
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let base = js::number(job.pubv.lock().unwrap().get("done"));
    let base = if base.is_finite() { base } else { 0.0 };
    let mut got = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match res.body.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                if q.quiet() && !job.cut.is_cut() {
                    return Err("The Python download stopped coming (nothing for 2 minutes). Press Try again.".into());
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
        (job.tick)();
    }
    if job.cut.is_cut() {
        return Err("This operation was aborted".into());
    }
    drop(q);
    drop(out);
    set_pub(job, |p| p["phase"] = json!("checking"));
    (job.tick)();
    if hash.hex() != js::string(get(own, "sha256")) {
        rm(&part);
        return Err("The Python download came through damaged (checksum didn't match). Press Try again.".into());
    }
    set_pub(job, |p| p["phase"] = json!("unpacking"));
    (job.tick)();
    let tmp = plus(&dir, ".download");
    rm(&tmp);
    let unpacked = crate::zip::unzip(&part, &tmp).and_then(|_| {
        rm(&dir);
        std::fs::rename(tmp.join("tools"), &dir).map_err(|e| e.to_string())
    });
    rm(&tmp);
    rm(&part);
    unpacked?;
    let exe = dir.join("python.exe");
    if !js::exists(&exe) {
        return Err("Python unpacked, but python.exe isn't where I expected. Press Try again.".into());
    }
    let _ = std::fs::write(dir.join("bob-python.json"), crate::saving::spaced(&json!({ "version": version, "from": url, "at": now_iso() }), 2));
    Ok(js::ps(&exe))
}

/// explainSetupError: plain words for the errors people actually hit.
pub fn explain_setup_error(msg: &str, os: &str) -> String {
    if msg.to_ascii_lowercase().contains("0xc0e90002") {
        let page = match os {
            "mac" => "https://www.python.org/downloads/macos/",
            "linux" => "https://www.python.org/downloads/source/",
            _ => "https://www.python.org/downloads/windows/",
        };
        return format!("Windows Smart App Control blocked a downloaded program. Press Try again: Windows sometimes checks a new program once. If it keeps happening, installing Python 3.12 from {page} also works, and I use that one instead.");
    }
    msg.to_string()
}

// ---------------------------------------------------------------- the audio workshop and the voices (audio.js)

/// One step of a set-up: a label, what it makes (the ready.json mark), and the work: a uv run (with its working
/// folder) or ACE-Step's download.
struct Step {
    label: &'static str,
    kind: Option<&'static str>,
    work: Work,
}

/// A uv step's arguments, from the job, the settings (with the Python found) and the pins.
type StepArgs = fn(&Job, &Value, &Value) -> Vec<String>;
/// What a uv step writes first (Chatterbox's overrides).
type StepPrep = fn(&Job, &Value, &Value) -> Res<()>;

enum Work {
    FetchAce,
    Uv { ace_cwd: bool, args: StepArgs, prep: Option<StepPrep> },
}

fn sys_py(cfg: &Value) -> String {
    js::string(cfg["audio"].get("systemPython"))
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn pin(pins: &Value, k: &str) -> String {
    js::string(pins["audio"]["pins"].get(k))
}

const CU128: &str = "https://download.pytorch.org/whl/cu128";

fn workshop_steps() -> Vec<Step> {
    vec![
        Step { label: "Getting ACE-Step 1.5 (music), pinned version", kind: None, work: Work::FetchAce },
        Step { label: "Setting up ACE-Step 1.5 and PyTorch (about 5 GB)", kind: Some("music"), work: Work::Uv { ace_cwd: true, prep: None, args: |_, c, _| vec!["sync".into(), "--python".into(), sys_py(c)] } },
        Step { label: "Making a private Python for sound effects", kind: None, work: Work::Uv { ace_cwd: false, prep: None, args: |_, c, _| vec!["venv".into(), "--python".into(), sys_py(c), js::ps(&workshop_dir(c).join("venv"))] } },
        Step {
            label: "Getting PyTorch for sound effects (about 3 GB)",
            kind: None,
            work: Work::Uv { ace_cwd: false, prep: None, args: |j, c, p| vec!["pip".into(), "install".into(), "--python".into(), python_exe(j, c), format!("torch=={}", pin(p, "TORCH")), format!("torchaudio=={}", pin(p, "TORCHAUDIO")), "--index-url".into(), CU128.into()] },
        },
        Step {
            label: "Getting AudioLDM 2 (sound effects)",
            kind: Some("sfx"),
            work: Work::Uv { ace_cwd: false, prep: None, args: |j, c, _| [vec!["pip".into(), "install".into(), "--python".into(), python_exe(j, c)], strs(&["diffusers", "transformers", "accelerate", "scipy"])].concat() },
        },
    ]
}

fn voice_steps(which: &str) -> Option<Vec<Step>> {
    match which {
        "kokoro" => Some(vec![
            Step { label: "Making a small private Python for the Kokoro voice", kind: None, work: Work::Uv { ace_cwd: false, prep: None, args: |_, c, _| vec!["venv".into(), "--python".into(), sys_py(c), js::ps(&workshop_dir(c).join("venv-kokoro"))] } },
            Step {
                label: "Getting Kokoro (about 80 MB, runs on the processor)",
                kind: Some("kokoro"),
                work: Work::Uv { ace_cwd: false, prep: None, args: |j, c, p| vec!["pip".into(), "install".into(), "--python".into(), voice_python(j, c, "kokoro"), format!("kokoro-onnx=={}", pin(p, "KOKORO_ONNX")), format!("soundfile=={}", pin(p, "SOUNDFILE"))] },
            },
        ]),
        "chatterbox" => Some(vec![
            Step { label: "Making a private Python for Chatterbox", kind: None, work: Work::Uv { ace_cwd: false, prep: None, args: |_, c, _| vec!["venv".into(), "--python".into(), sys_py(c), js::ps(&workshop_dir(c).join("venv-chatterbox"))] } },
            Step {
                label: "Getting PyTorch for Chatterbox (about 3 GB)",
                kind: None,
                work: Work::Uv { ace_cwd: false, prep: None, args: |j, c, p| vec!["pip".into(), "install".into(), "--python".into(), voice_python(j, c, "chatterbox"), format!("torch=={}", pin(p, "TORCH")), format!("torchaudio=={}", pin(p, "TORCHAUDIO")), "--index-url".into(), CU128.into()] },
            },
            Step {
                label: "Getting Chatterbox",
                kind: Some("chatterbox"),
                work: Work::Uv {
                    ace_cwd: false,
                    // Chatterbox pins torch 2.6, which can't use RTX 50-series cards: these overrides give it the same
                    // CUDA 12.8 torch the other audio tools use.
                    prep: Some(|_, c, p| std::fs::write(workshop_dir(c).join("chatterbox-overrides.txt"), format!("torch=={}\ntorchaudio=={}\n", pin(p, "TORCH"), pin(p, "TORCHAUDIO"))).map_err(|e| e.to_string())),
                    args: |j, c, p| {
                        vec![
                            "pip".into(),
                            "install".into(),
                            "--python".into(),
                            voice_python(j, c, "chatterbox"),
                            format!("chatterbox-tts=={}", pin(p, "CHATTERBOX")),
                            "--override".into(),
                            js::ps(&workshop_dir(c).join("chatterbox-overrides.txt")),
                            "--extra-index-url".into(),
                            CU128.into(),
                            "--index-strategy".into(),
                            "unsafe-best-match".into(),
                        ]
                    },
                },
            },
        ]),
        _ => None,
    }
}

/// Downloads a whole file from GitHub's code server (fetchAce, fetchCode). Node allows these 15 minutes in all; the
/// port has a connect timeout, the two-minute quiet guard and the stop button instead. Err((status, why)).
fn fetch_file(job: &Job, url: &str, to: &Path) -> Result<u64, (Option<u16>, String)> {
    let cut = shop::child_cut(job.cut);
    let q = Quiet::new(cut.clone(), shop::QUIET);
    let (mut res, _) = open_follow(job.fetch, url, &[("user-agent".into(), "Bob".into())], &cut).map_err(|e| (None, e))?;
    if !(200..300).contains(&res.status) {
        return Err((Some(res.status), String::new()));
    }
    let mut out = std::fs::File::create(to).map_err(|e| (None, e.to_string()))?;
    let mut got = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match res.body.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                drop(out);
                rm(to);
                if q.quiet() && !job.cut.is_cut() {
                    return Err((None, "The download stopped coming (nothing for 2 minutes). Try again.".into()));
                }
                return Err((None, if job.cut.is_cut() { "This operation was aborted".into() } else { e.to_string() }));
            }
        };
        if n == 0 {
            break;
        }
        q.poke();
        got += n as u64;
        out.write_all(&buf[..n]).map_err(|e| (None, e.to_string()))?;
    }
    if job.cut.is_cut() {
        return Err((None, "This operation was aborted".into()));
    }
    Ok(got)
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// fetchAce: ACE-Step 1.5's code at the pinned commit, straight from GitHub, unpacked into audio-workshop/ace-step-1.5.
fn fetch_ace(job: &Job, cfg: &Value) -> Res<()> {
    let commit = pin(job.pins, "ACE_STEP_15_COMMIT");
    if !is_hex(&commit, 40) {
        return Err("The music package isn't pinned to a checked version, so I won't install it.".into());
    }
    if js::exists(&ace_dir(cfg).join("pyproject.toml")) {
        return Ok(());
    }
    let zip = workshop_dir(cfg).join("ace-step-1.5.zip");
    let got = match fetch_file(job, &format!("https://codeload.github.com/ACE-Step/ACE-Step-1.5/zip/{commit}"), &zip) {
        Ok(n) => n,
        Err((Some(status), _)) => return Err(format!("Couldn't fetch ACE-Step 1.5 ({status}).")),
        Err((None, why)) => return Err(why),
    };
    set_pub(job, |p| p["done"] = json!(got));
    (job.tick)();
    let tmp = workshop_dir(cfg).join("ace-tmp");
    rm(&tmp);
    crate::zip::unzip(&zip, &tmp)?;
    let inner = names(&tmp).into_iter().map(|d| tmp.join(d)).find(|d| js::exists(&d.join("pyproject.toml"))).ok_or("The ACE-Step 1.5 download had no project in it.")?;
    std::fs::rename(&inner, ace_dir(cfg)).map_err(|e| e.to_string())?;
    rm(&tmp);
    rm(&zip);
    Ok(())
}

/// setupSteps: a Python found or got, then each step in turn, its mark written to ready.json as it is done.
fn setup_steps(job: &Job, steps: Vec<Step>) -> Res<Value> {
    set_pub(job, |p| {
        p["steps"] = json!(["finding", "downloading", "checking", "unpacking", "setup", "done"]);
        p["fileCount"] = json!(steps.len());
        p["phase"] = json!("setup");
        p["file"] = json!("Looking for Python 3.12 or 3.11 on this replicant matrix");
    });
    (job.tick)();
    // Node keeps the Python it found in its live settings (cfg.audio.systemPython); here it lives for the set-up.
    let mut cfg = job.cfg.clone();
    let py = match find_system_python(job, &cfg) {
        Some(p) => p,
        None => {
            set_pub(job, |p| p["file"] = json!("No Python here yet: getting my own (about 15 MB, kept in my folder)"));
            (job.tick)();
            get_own_python(job, &cfg)?
        }
    };
    if !cfg["audio"].is_object() {
        cfg["audio"] = json!({});
    }
    cfg["audio"]["systemPython"] = json!(py);
    // What is already set up stays.
    let mut made = js::read_json_strict(&marker(&cfg)).filter(Value::is_object).unwrap_or_else(|| json!({}));
    for (i, s) in steps.iter().enumerate() {
        set_pub(job, |p| {
            p["phase"] = json!("setup");
            p["file"] = json!(s.label);
            p["fileIndex"] = json!(i + 1);
            p["total"] = json!(0);
            p["done"] = json!(0);
        });
        (job.tick)();
        match &s.work {
            Work::FetchAce => fetch_ace(job, &cfg)?,
            Work::Uv { ace_cwd, args, prep } => {
                if let Some(prep) = prep {
                    prep(job, &cfg, job.pins)?;
                }
                let cwd = if *ace_cwd { ace_dir(&cfg) } else { workshop_dir(&cfg) };
                let a = args(job, &cfg, job.pins);
                let env = uv_env(job, &cfg);
                let uv = js::ps(&uv_exe(job));
                let go = || run_prog(job, &uv, &a, Some(&cwd), &env, b"", 3000, 400, &mut uv_detail(job));
                // Smart App Control sometimes blocks a program on its first run only, so one retry is worth it.
                if let Err(e) = go() {
                    if !e.message.to_ascii_lowercase().contains("0xc0e90002") {
                        return Err(e.message);
                    }
                    set_pub(job, |p| p["detail"] = json!("Windows held the program back for a check. Trying once more..."));
                    (job.tick)();
                    go()?;
                }
            }
        }
        if let Some(kind) = s.kind {
            made[kind] = json!(true);
            made["python"] = json!(py);
            let mut keep = made.clone();
            keep["at"] = json!(now_iso());
            std::fs::write(marker(&cfg), crate::saving::compact(&keep)).map_err(|e| e.to_string())?;
        }
    }
    set_pub(job, |p| p["detail"] = json!(""));
    Ok(made)
}

/// setupWorkshop: music and sound effects.
pub fn setup_workshop(job: &Job) -> Res<Value> {
    setup_steps(job, workshop_steps()).map_err(|e| explain_setup_error(&e, job.m.os()))
}

/// setupVoice: Kokoro or Chatterbox on their own, without the 12 GB of music and sound effects.
pub fn setup_voice(job: &Job, which: &str) -> Res<Value> {
    let steps = voice_steps(which).ok_or("No such voice.")?;
    setup_steps(job, steps).map_err(|e| explain_setup_error(&e, job.m.os()))
}

// ---------------------------------------------------------------- the 3D workshop (model3d.js)

fn shop_dir(cfg: &Value) -> PathBuf {
    agent_dir(cfg).join("3d-workshop")
}

fn models_dir(cfg: &Value) -> PathBuf {
    match cfg["bobModelsDir"].as_str().filter(|s| !s.is_empty()) {
        Some(d) => PathBuf::from(d).join("3d"),
        None => agent_dir(cfg).join("models").join("3d"),
    }
}

/// MODEL3D_DIR: Bob's model3d folder, outside the app's archive.
fn model3d_dir(job: &Job) -> PathBuf {
    crate::voice_run::unpacked(job.m).join("model3d")
}

/// machineKey: the computers the 3D add-ons are built for.
pub fn machine_key(os: &str, arch: &str) -> &'static str {
    match (os, arch) {
        ("win", "x64") => "win-x64",
        ("linux", "x64") => "linux-x64",
        _ => "",
    }
}

/// addonAllowed: only Bob's own GitHub releases (and the file host GitHub sends them from).
pub fn addon_allowed(u: &str) -> bool {
    let Some((scheme, host, path)) = shop::url_parts(u) else { return false };
    let host = shop::host_name(&host).to_ascii_lowercase();
    static GH: OnceLock<regex::Regex> = OnceLock::new();
    let gh = GH.get_or_init(|| re(r"(?i)^/MouseWurX/Bob/releases/download/"));
    scheme == "https" && ((host == "github.com" && gh.is_match(&path)) || host == "githubusercontent.com" || host.ends_with(".githubusercontent.com"))
}

/// addonsFor: the add-on wheels for this computer, or None (no pins: no Get button).
fn addons_for(key: &str, addons: &Value) -> Option<Vec<Value>> {
    let list = addons.get(key)?.as_array()?;
    if !truthy(get(addons, "release")) || list.is_empty() {
        return None;
    }
    let ok = list.iter().all(|w| is_hex(&js::string(get(w, "sha256")), 64) && addon_allowed(&js::string(get(w, "url"))) && js::string(get(w, "name")).ends_with(".whl"));
    ok.then(|| list.clone())
}

/// model3dWhy: why there's no Get button here, or None.
fn model3d_why(os: &str, arch: &str, addons: &Value) -> Option<String> {
    if os == "mac" {
        return Some("Picture to 3D needs an NVIDIA graphics card, which Macs don't have. Send the job to a PC Bob over Bob-Net instead (Settings, Bob-Net, Send jobs).".into());
    }
    let key = machine_key(os, arch);
    if key.is_empty() {
        return Some("Picture to 3D needs an NVIDIA graphics card on a 64-bit Windows or Linux PC. Send the job to a PC Bob over Bob-Net instead.".into());
    }
    if addons_for(key, addons).is_none() {
        return Some("Picture to 3D's add-ons aren't built and checked for this kind of computer in this build of Bob yet, so there's nothing to download.".into());
    }
    None
}

pub const GATED_WORDS: &str = "Everything is set up except one part: Hugging Face refused one of the 3D brains (it may have been made private or gated since this build of Bob). Nothing else was changed. If you have a Hugging Face account that can open it, put a read token in HF_TOKEN in the environment Bob starts from and press Get again; Bob carries on from where he stopped.";

/// runProg as model3d.js runs it: 4000 characters kept, the last 500 shown.
fn run_3d(job: &Job, exe: &str, args: &[String], cwd: Option<&Path>, env: &[(String, String)], input: &[u8], on_line: &mut dyn FnMut(&str)) -> Result<String, Failed> {
    run_prog(job, exe, args, cwd, env, input, 4000, 500, on_line)
}

/// fetchCode: TRELLIS.2's code at the pinned commit, from GitHub, unpacked into 3d-workshop/trellis2.
fn fetch_code(job: &Job, cfg: &Value, commit: &str) -> Res<()> {
    if !is_hex(commit, 40) {
        return Err("TRELLIS.2 isn't pinned to a checked version, so I won't install it.".into());
    }
    let dest = shop_dir(cfg).join("trellis2");
    if js::read_json(&dest.join("bob-trellis2.json")).is_some_and(|m| m.get("commit").and_then(Value::as_str) == Some(commit)) {
        return Ok(());
    }
    let zip = shop_dir(cfg).join("trellis2.zip");
    match fetch_file(job, &format!("https://codeload.github.com/microsoft/TRELLIS.2/zip/{commit}"), &zip) {
        Ok(_) => {}
        Err((Some(status), _)) => return Err(format!("Couldn't fetch TRELLIS.2 ({status}).")),
        Err((None, why)) => return Err(why),
    }
    let tmp = shop_dir(cfg).join("trellis2-tmp");
    rm(&tmp);
    crate::zip::unzip(&zip, &tmp)?;
    let inner = names(&tmp).into_iter().map(|d| tmp.join(d)).find(|d| js::exists(&d.join("trellis2").join("__init__.py"))).ok_or("The TRELLIS.2 download had no code in it.")?;
    rm(&dest);
    std::fs::rename(&inner, &dest).map_err(|e| e.to_string())?;
    rm(&tmp);
    rm(&zip);
    std::fs::write(dest.join("bob-trellis2.json"), crate::saving::compact(&json!({ "commit": commit, "at": now_iso() }))).map_err(|e| e.to_string())?;
    Ok(())
}

/// setupModel3d: a private Python 3.12, PyTorch for NVIDIA cards, the checked add-ons, TRELLIS.2's code and the
/// weights, then 3d-workshop/ready.json.
pub fn setup_model3d(job: &Job) -> Res<Value> {
    let cfg = job.cfg;
    let p3 = &job.pins["model3d"];
    let (os, arch) = (job.m.os(), job.m.arch.as_str());
    let key = machine_key(os, arch);
    let Some(wheels) = addons_for(key, &p3["addons"]) else {
        let why = if key.is_empty() { model3d_why(os, arch, &p3["addons"]) } else { model3d_why(if key == "win-x64" { "win" } else { "linux" }, "x64", &p3["addons"]) };
        return Err(why.unwrap_or_default());
    };
    let dir = shop_dir(cfg);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let env = vec![("UV_CACHE_DIR".to_string(), js::ps(&dir.join("cache"))), ("UV_PYTHON_DOWNLOADS".into(), "never".into())];
    set_pub(job, |p| {
        p["steps"] = json!(["finding", "downloading", "checking", "unpacking", "setup", "done"]);
        p["fileCount"] = json!(7);
    });
    let step = |i: u32, label: &str| {
        set_pub(job, |p| {
            p["phase"] = json!("setup");
            p["fileIndex"] = json!(i);
            p["file"] = json!(label);
            p["total"] = json!(0);
            p["done"] = json!(0);
            p["detail"] = json!("");
        });
        (job.tick)();
    };
    let uv_path = js::ps(&uv_exe(job));
    let uv = |args: Vec<String>| run_3d(job, &uv_path, &args, Some(&dir), &env, b"", &mut uv_detail(job)).map(|_| ()).map_err(String::from);
    let s = |k: &str| js::string(p3.get(k));

    step(1, "Looking for Python 3.12");
    let found = find_system_python(job, cfg);
    let is312 = |py: &str| run_3d(job, py, &["--version".into()], None, &[], b"", &mut |_| {}).is_ok_and(|out| out.contains("3.12."));
    let py = match found.filter(|py| is312(py)) {
        Some(py) => py,
        None => {
            set_pub(job, |p| p["file"] = json!("Getting my own Python 3.12 (about 15 MB, kept in my folder)"));
            (job.tick)();
            get_own_python(job, cfg)?
        }
    };

    step(2, "Making a private Python for the 3D workshop");
    uv(vec!["venv".into(), "--python".into(), py.clone(), js::ps(&dir.join("venv"))])?;
    let vpy = js::ps(&venv_python(job, &dir.join("venv")));

    step(3, "Getting PyTorch for NVIDIA cards (about 3 GB)");
    uv(vec!["pip".into(), "install".into(), "--python".into(), vpy.clone(), format!("torch=={}", s("torch")), format!("torchvision=={}", s("torchvision")), format!("xformers=={}", s("xformers")), "--index-url".into(), s("cudaIndex")])?;

    step(4, "Getting the 3D add-ons (built by GitHub for Bob, checked)");
    let wdir = dir.join("wheels");
    rm(&wdir);
    std::fs::create_dir_all(&wdir).map_err(|e| e.to_string())?;
    let total: f64 = wheels.iter().map(|w| js::number(get(w, "bytes"))).filter(|n| n.is_finite()).sum();
    set_pub(job, |p| {
        p["total"] = js::num(total);
        p["done"] = json!(0);
    });
    let mut files = Vec::new();
    for w in &wheels {
        let asset = json!({ "name": w["name"], "browser_download_url": w["url"], "size": w["bytes"], "pinnedSha256": w["sha256"] });
        let f = grab_from(job, &asset, &wdir, false, &addon_allowed)?.ok_or("fetch failed")?;
        files.push(js::ps(&f));
    }
    uv([strs(&["pip", "install", "--python"]), vec![vpy.clone(), "--no-deps".into()], files].concat())?;

    step(5, "Getting the other packages TRELLIS.2 uses");
    let runtime: Vec<String> = p3["runtime"][if os == "win" { "win" } else { "linux" }].as_array().into_iter().flatten().map(|v| js::string(Some(v))).collect();
    uv([strs(&["pip", "install", "--python"]), vec![vpy.clone()], runtime, vec!["--extra-index-url".into(), s("cudaIndex"), "--index-strategy".into(), "unsafe-best-match".into()]].concat())?;

    step(6, "Getting TRELLIS.2 (pinned version)");
    let commit = s("trellis");
    fetch_code(job, cfg, &commit)?;

    step(7, &format!("Getting the 3D brains (about {} GB, first time only)", js::string(p3.get("weightsGB"))));
    set_pub(job, |p| p["total"] = json!(0));
    let runner = match cfg.get("model3dScript").filter(|v| truthy(Some(v))) {
        Some(r) => js::string(Some(r)),
        None => js::ps(&model3d_dir(job).join("bob-trellis.py")),
    };
    let mut wenv = vec![("PYTHONUNBUFFERED".to_string(), "1".to_string()), ("HF_HUB_DISABLE_TELEMETRY".into(), "1".into())];
    if let Some(t) = job.m.env("HF_TOKEN").filter(|t| !t.is_empty()) {
        wenv.push(("HF_TOKEN".into(), t.to_string()));
    }
    let input = crate::saving::compact(&json!({ "action": "download", "models": js::ps(&models_dir(cfg)), "sources": js::ps(&model3d_dir(job).join("sources.json")) }));
    static PROGRESS: OnceLock<regex::Regex> = OnceLock::new();
    let progress = PROGRESS.get_or_init(|| re(r"^PROGRESS (\d+)/(\d+) (.*)$"));
    let mut on = |l: &str| {
        if let Some(c) = progress.captures(l) {
            let words = js::slice(&c[3], 120);
            set_pub(job, |p| p["detail"] = json!(words));
            (job.tick)();
        }
    };
    if let Err(e) = run_3d(job, &vpy, &[runner], None, &wenv, input.as_bytes(), &mut on) {
        let seen = e.tail.as_deref().filter(|t| !t.is_empty()).unwrap_or(&e.message);
        if seen.contains("GATED ") {
            return Err(GATED_WORDS.into());
        }
        return Err(e.message);
    }
    std::fs::write(dir.join("ready.json"), crate::saving::spaced(&json!({ "ready": true, "python": py, "release": p3["addons"]["release"], "trellis": commit, "at": now_iso() }), 2)).map_err(|e| e.to_string())?;
    set_pub(job, |p| p["detail"] = json!(""));
    Ok(json!({ "version": format!("TRELLIS.2 {}", commit.chars().take(7).collect::<String>()) }))
}

/// The engine's `after`: the set-up once uv is in place.
pub fn after(job: &Job, id: &str) -> Res<()> {
    match id {
        "audio" => setup_workshop(job).map(|_| ()),
        "kokoro" | "chatterbox" => setup_voice(job, id).map(|_| ()),
        "model3d" => setup_model3d(job).map(|_| ()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_for_the_add_ons_and_python() {
        assert!(addon_allowed("https://github.com/MouseWurX/Bob/releases/download/model3d-addons-16/x.whl"));
        assert!(addon_allowed("https://release-assets.githubusercontent.com/x"));
        assert!(!addon_allowed("https://github.com/someone/else/releases/download/a/x.whl"));
        assert!(!addon_allowed("http://github.com/MouseWurX/Bob/releases/download/a/x.whl"));
        assert!(nuget_allowed("https://api.nuget.org/v3-flatcontainer/python/3.12.10/python.3.12.10.nupkg"));
        assert!(!nuget_allowed("https://nuget.org.example/x"));
    }

    #[test]
    fn the_add_ons_need_a_release_and_checked_wheels() {
        let w = json!({ "name": "a.whl", "url": "https://github.com/MouseWurX/Bob/releases/download/r/a.whl", "sha256": "a".repeat(64) });
        assert!(addons_for("win-x64", &json!({ "release": "r", "win-x64": [w.clone()] })).is_some());
        assert!(addons_for("win-x64", &json!({ "release": "", "win-x64": [w.clone()] })).is_none());
        assert!(addons_for("win-x64", &json!({ "release": "r", "win-x64": [] })).is_none());
        let mut bad = w;
        bad["sha256"] = json!("nope");
        assert!(addons_for("win-x64", &json!({ "release": "r", "win-x64": [bad] })).is_none());
        assert_eq!(machine_key("linux", "arm64"), "");
        assert!(model3d_why("mac", "arm64", &json!({})).unwrap().contains("Macs don't have"));
    }

    #[test]
    fn pythons_are_looked_for_oldest_first_and_errors_are_explained() {
        let mut d = vec!["cpython-3.12.10-windows-x86_64-none", "cpython-3.11.9-windows-x86_64-none", "cpython-3.12.2-windows-x86_64-none"];
        d.sort_by(|a, b| by_version(a, b));
        assert_eq!(d, vec!["cpython-3.11.9-windows-x86_64-none", "cpython-3.12.2-windows-x86_64-none", "cpython-3.12.10-windows-x86_64-none"]);
        assert_eq!(unix_python_guesses("linux"), vec!["/usr/bin/python3.12", "/usr/local/bin/python3.12", "/usr/bin/python3.11", "/usr/local/bin/python3.11"]);
        assert!(explain_setup_error("uv failed (code 1): 0xC0E90002", "win").starts_with("Windows Smart App Control blocked"));
        assert_eq!(explain_setup_error("other", "win"), "other");
        assert_eq!(base_name("/a/b/uv"), "uv");
        assert_eq!(base_name("C:\\x\\py.exe"), "py.exe");
    }
}
