// Teach it (lab-teach.js): fine-tuning here or rented, chosen by what fits. One card: pick a brain and a lesson set,
// and the Lab says where it can be taught and why.
// - Here: an adapter (LoRA) taught against the brain held in 4-bit on this computer's own card, with the Trainer pack
//   (uv, Python and the usual training libraries, downloaded only when the person asks, removable). The adapter is
//   folded into a new brain file with llama.cpp's converters and llama-export-lora, so the result is an ordinary brain
//   file. Quick quiz before and after. Squeeze-aware teaching (way "squeeze") teaches the whole brain at 16-bit with
//   every weight rounded like the running file, then compares the plain and the squeeze-aware files.
// - Rented: the same brain and lessons saved as a Forge plan with its caps at 0. Nothing is rented from here: the
//   Forge tab's purchase card starts it.
//
// Routes, all POST, on this computer only, group "lab-jobs": /api/lab/teach/plan, /start, /rented, /use, /trainer,
// /trainer/remove. GET /api/lab/teach is lab_view.rs's get_teach.
//
// teach.py and fetch.py (crates/brain/data/lab/) are Bob's, byte for byte (lab-teach-script.js TEACH_PY and FETCH_PY),
// written into the Trainer pack's folder before each run. fetch.py downloads a brain's full weights from Hugging Face
// on the person's own ask; HF_HUB_DISABLE_TELEMETRY is set for every Python run (no data out).
//
// Divergences, on purpose:
// - Downloads go through the brain's Fetch with Stop looked at between pieces, and follow redirects; a download that
//   stops leaves its .part file.
// - Each program's output lines are read as they come (lab_challenge.rs run_tool_lines), in the program's own folder.
//
// Shared with the Best answers page (its port, another slice): fetch_base, fold_full, write_scripts, trainer_state and
// quiz_file are pub(crate) for it.

use crate::js::{self, get, truthy};
use crate::lab::{lab_brains, lab_dir, lab_models_dir, lesson_sets};
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_hf::{encode_uri_component, get_follow, hf_lookup, key_value, parse_hf_ref};
use crate::lab_jobs::{body, slug_of, write_json};
use crate::lab_play::{page_log, reply, run_job, Ctx, Spec};
use crate::lab_run::{card_check, child_env, preflight, start_server, Log, Serve};
use crate::lab_view::{exe, tool};
use crate::outside::Cut;
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(crate) const TEACH_PY: &str = include_str!("../data/lab/teach.py");
pub(crate) const FETCH_PY: &str = include_str!("../data/lab/fetch.py");

/// The running files squeeze-aware teaching can aim at.
pub const SQUEEZE_TYPES: [&str; 3] = ["Q5_K_M", "Q4_K_M", "Q3_K_M"];

fn lv() -> &'static Value {
    &crate::voice::tables()["labView"]
}

fn trainer_table() -> &'static Value {
    &lv()["trainer"]
}

fn nt(f: f64) -> String {
    js::num_text(f)
}

// ---------------------------------------------------------------- the fit rule

/// What teachFit is given about the computer and the brain.
#[derive(Default, Clone)]
pub struct FitAsk {
    pub card_gb: f64,
    pub params_b: f64,
    pub moe: bool,
    pub os: String,
    pub arch: String,
    pub nvidia: bool,
    pub unified: bool,
    pub sixteen: bool,
}

/// teachFit: { here, limitB, why }. Card memory gives the biggest dense brain taught here (adapter on a 4-bit base),
/// and a mixture of experts by its total; the ways that change the brain's own weights hold every weight at 16-bit.
pub fn teach_fit(a: &FitAsk) -> Value {
    let no = |limit: f64, why: String| json!({ "here": false, "limitB": js::num(limit), "why": why });
    if a.os == "android" || (a.os == "linux" && a.arch == "arm64") {
        return no(0.0, "Phones and the Raspberry Pi can't teach a brain themselves: their chips have no room for training. It goes rented.".into());
    }
    if a.card_gb == 0.0 || a.card_gb.is_nan() {
        return no(0.0, "There's no graphics card here the trainer can use, so it goes rented.".into());
    }
    if !a.unified && !a.nvidia {
        return no(0.0, "Teaching here needs an NVIDIA card for now (the 4-bit trainer is built for it). It goes rented.".into());
    }
    let eff = if a.unified { a.card_gb / 2.0 } else { a.card_gb };
    let rows: Vec<[f64; 3]> = lv()["fitRows"].as_array().into_iter().flatten().map(|r| [js::number(r.get(0)), js::number(r.get(1)), js::number(r.get(2))]).collect();
    let row = rows.iter().rev().find(|r| eff >= r[0]).copied();
    let s16 = if a.sixteen && !a.unified { (((a.card_gb - 4.0) / 2.6) * 2.0).floor() / 2.0 } else { 0.0 };
    let too_little = if a.sixteen && !a.unified { s16 < 0.5 } else { row.is_none() };
    if too_little {
        let how = if a.unified { " on a Mac" } else if a.sixteen { " this way" } else { "" };
        return no(0.0, format!("{} GB of graphics memory is too little to teach even a small brain{how}. It goes rented.", nt(a.card_gb)));
    }
    let limit = if a.sixteen && !a.unified { s16 } else if a.moe { row.unwrap()[2] } else { row.unwrap()[1] };
    let words = format!(
        "With {} GB{}, Bob can teach {} up to about {} billion weights here{}.",
        nt(a.card_gb),
        if a.unified { " shared with the Mac" } else { " on the card" },
        if a.moe { "a mixture of experts" } else { "a brain" },
        nt(limit),
        if a.unified { " (16-bit on a Mac)" } else if a.sixteen { " this way (it works on the brain at 16-bit, so about half the usual size)" } else { "" }
    );
    if !(a.params_b > 0.0) {
        return no(limit, format!("{words} Bob doesn't know this brain's size yet, so look it up first."));
    }
    if a.params_b <= limit {
        json!({ "here": true, "limitB": js::num(limit), "why": format!("{words} This one has {} billion, so it fits.", nt(a.params_b)) })
    } else {
        no(limit, format!("{words} This one has {} billion, so it goes rented.", nt(a.params_b)))
    }
}

/// Lessons an hour here: about 2,000 for a 4B brain on a 16 GB card, fewer for bigger brains.
pub fn lessons_per_hour(params_b: f64) -> f64 {
    let p = if params_b == 0.0 || params_b.is_nan() { 4.0 } else { params_b };
    js::round(8000f64.min(150f64.max((2000.0 * 4.0) / 0.5f64.max(p))))
}

/// Disk while it works (the full weights, a full-size file of the original and of the taught brain, two running files)
/// and kept after (the two running files and the adapter), in GB.
pub fn teach_disk_gb(params_b: f64, download: bool) -> (f64, f64) {
    ((params_b * ((if download { 2.0 } else { 0.0 }) + 2.0 + 2.0 + 1.2) + 1.0).ceil(), (params_b * 1.2 + 0.5).ceil())
}

// ---------------------------------------------------------------- the Trainer pack

pub(crate) fn trainer_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "agentDir"))).join("trainer")
}

/// The trainer's Python: a private copy of the signed Python on Windows, a venv elsewhere.
pub(crate) fn trainer_python(dir: &Path, os: &str) -> PathBuf {
    if os == "win" {
        dir.join("python-signed").join("python.exe")
    } else {
        dir.join("venv").join("bin").join("python")
    }
}

/// trainerState: { ok, dir, python, version, sizeGB, supported }.
pub(crate) struct Trainer {
    pub ok: bool,
    pub dir: PathBuf,
    pub python: PathBuf,
    pub size_gb: f64,
    pub supported: bool,
}

pub(crate) fn trainer_state(cfg: &Value, m: &Machine) -> Trainer {
    let dir = trainer_dir(cfg);
    let rec = js::read_json_strict(&dir.join("trainer.json")).unwrap_or(Value::Null);
    let os = m.os();
    let python = match get(&rec, "python").filter(|p| truthy(Some(p))) {
        Some(p) => dir.join(js::string(Some(p))),
        None => trainer_python(&dir, os),
    };
    let ok = truthy(get(&rec, "ok")) && js::exists(&python) && js::exists(&dir.join("llama.cpp").join("convert_hf_to_gguf.py"));
    let size = trainer_table()["sizeGB"][if os == "mac" { "mac" } else { "cuda" }].as_f64().unwrap_or(7.0);
    Trainer { ok, dir, python, size_gb: size, supported: os != "android" && !(os == "linux" && m.arch == "arm64") }
}

/// The Python steps write their own scripts into the Trainer pack's folder before each run.
pub(crate) fn write_scripts(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("teach.py"), TEACH_PY).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("fetch.py"), FETCH_PY).map_err(|e| e.to_string())
}

fn uv_asset(os: &str, arch: &str) -> String {
    let a = if arch == "arm64" { "aarch64" } else { "x86_64" };
    match os {
        "win" => format!("uv-{a}-pc-windows-msvc.zip"),
        "mac" => format!("uv-{a}-apple-darwin.tar.gz"),
        _ => format!("uv-{a}-unknown-linux-gnu.tar.gz"),
    }
}

fn uv_url(os: &str, arch: &str) -> String {
    format!("https://github.com/astral-sh/uv/releases/download/{}/{}", js::string(trainer_table().get("uv")), uv_asset(os, arch))
}

fn llama_src_url() -> String {
    format!("https://github.com/ggml-org/llama.cpp/archive/refs/tags/{}.tar.gz", js::string(trainer_table().get("llamacpp")))
}

fn tar_exe(m: &Machine) -> PathBuf {
    if m.os() == "win" {
        PathBuf::from(m.env("SystemRoot").unwrap_or("C:\\Windows")).join("System32").join("tar.exe")
    } else {
        PathBuf::from("tar")
    }
}

/// Windows Smart App Control (or another app-control policy) blocking a program shows as os error 4551 or 0xc0e90002.
/// Bob says so in plain words and changes no security setting.
pub(crate) fn blocked_words(e: String) -> String {
    if jsre_test(r"\b4551\b|0xc0e90002|Application Control policy has blocked", "i", &e) {
        "Windows Smart App Control blocked a program the trainer needs, so it stopped. Bob doesn't change Windows security settings. Press Try again: Windows sometimes checks a new program once. If it keeps happening, the Teach it log names the file, and Teach it rented still works.".into()
    } else {
        e
    }
}

fn jsre_test(src: &str, flags: &str, text: &str) -> bool {
    crate::agent::jsre::test(src, flags, text)
}

pub(crate) const NO_CUDA: &str = "The training libraries installed, but they can't see your NVIDIA card. Update the NVIDIA driver (Bob needs a recent one), then press Try again. Teaching rented still works.";

fn is_nvidia(name: &str) -> bool {
    jsre_test("nvidia|geforce|rtx|quadro|tesla", "i", name)
}

fn gpu_name(m: &Machine) -> String {
    m.gpu.as_ref().map(|g| js::string_or_empty(get(g, "name"))).unwrap_or_default()
}

/// lab-jobs.js runTool with onLine: a program to its end in its own folder. Err "<name> stopped (code n): <last two
/// lines>", or the Smart App Control words.
pub(crate) fn tool_run(exe: &Path, args: &[String], env: &[(String, String)], stop: &Signal, log: Log, on_line: &dyn Fn(&str)) -> Result<String, String> {
    log(&format!("{} {}", crate::lab_run::base(exe), args.join(" ")));
    let (code, out, err) = crate::lab_challenge::run_tool_lines(exe, args, env, stop, on_line).map_err(|e| blocked_words(format!("Couldn't start {}: {e}", crate::lab_run::base(exe))))?;
    let tail = crate::runner::tail(&format!("{out}{err}"), 4000);
    log(&crate::runner::tail(&tail, 1500));
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    if code == Some(0) {
        return Ok(tail);
    }
    let lines: Vec<&str> = tail.split('\n').filter(|l| !l.is_empty()).collect();
    let last = lines[lines.len().saturating_sub(2)..].join(" | ");
    Err(blocked_words(format!("{} stopped (code {}): {last}", crate::lab_run::base(exe), code.map(|c| c.to_string()).unwrap_or_else(|| "null".into()))))
}

/// download(url, out): through the brain's Fetch, redirects followed, the person's HF_TOKEN only to huggingface.co,
/// written to `out`.part and renamed when whole. Refuses past `max_bytes`.
pub(crate) fn download(b: &Brain, url: &str, out: &Path, token: &str, max_bytes: f64, stop: &Signal, on_progress: &mut dyn FnMut(f64, f64)) -> Result<f64, String> {
    let cut = Cut::new();
    let mut res = get_follow(b.fetch.as_ref(), url, token, &cut).map_err(|_| "The download couldn't reach its server.".to_string())?;
    if !(200..300).contains(&res.status) {
        return Err(format!("The download answered {}.", res.status));
    }
    let total = res.header("content-length").map(js::str_number).filter(|n| n.is_finite()).unwrap_or(0.0);
    if total > max_bytes {
        return Err(format!("That's {} GB, more than the Lab will download for this.", nt(js::round(total / 1e9))));
    }
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = PathBuf::from(format!("{}.part", out.display()));
    let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut got = 0f64;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        if stop.aborted() {
            cut.cut();
            return Err(STOPPED.into());
        }
        let n = res.body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        got += n as f64;
        if got > max_bytes {
            return Err("The download is bigger than the Lab allows for this.".into());
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        on_progress(got, total);
    }
    drop(f);
    std::fs::rename(&part, out).map_err(|e| e.to_string())?;
    Ok(got)
}

/// findFile: a file by name, three folders deep at most, files before folders.
fn find_file(dir: &Path, name: &str, depth: u32) -> Option<PathBuf> {
    let mut ents: Vec<(String, bool)> = std::fs::read_dir(dir).ok()?.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
    ents.sort();
    if let Some((n, _)) = ents.iter().find(|(n, d)| !d && n == name) {
        return Some(dir.join(n));
    }
    if depth > 0 {
        for (n, d) in &ents {
            if *d {
                if let Some(f) = find_file(&dir.join(n), name, depth - 1) {
                    return Some(f);
                }
            }
        }
    }
    None
}

/// The environment the trainer's programs get: the brain's own, with uv's folders and no telemetry.
fn trainer_env(b: &Brain, dir: &Path) -> Vec<(String, String)> {
    let mut env = child_env(b);
    for (k, v) in [("UV_CACHE_DIR", js::ps(&dir.join("cache"))), ("UV_PYTHON_INSTALL_DIR", js::ps(&dir.join("python"))), ("PYTHONIOENCODING", "utf-8".into()), ("HF_HUB_DISABLE_TELEMETRY", "1".into())] {
        env.retain(|(x, _)| x != k);
        env.push((k.into(), v));
    }
    env
}

/// startTrainerInstall: uv, Python in its own folder, the training libraries, llama.cpp's converters.
pub(crate) fn start_trainer_install(b: &Brain) -> Result<Value, String> {
    let cfg = b.cfg();
    // canStart(lab, { room: false })
    crate::lab_write::lesson_checks(b, &cfg)?;
    let m = b.machine.clone();
    let st = trainer_state(&cfg, &m);
    if !st.supported {
        return Err("The Trainer pack doesn't run on this replicant matrix. Teach it rented instead.".into());
    }
    let t = trainer_table();
    let win = m.os() == "win";
    let steps = vec![
        ("uv".to_string(), format!("Get uv {} (it installs Python and the libraries)", js::string(t.get("uv")))),
        ("python".to_string(), if win { format!("Copy Bob's own signed Python {} into its own folder", js::string(t.get("python"))) } else { format!("Get Python {} in its own folder", js::string(t.get("python"))) }),
        ("libs".to_string(), "Get the training libraries (the big part)".to_string()),
        ("conv".to_string(), format!("Get llama.cpp {}'s converters", js::string(t.get("llamacpp")))),
    ];
    let mut spec = Spec::new("trainer", "Get the Trainer pack".into(), json!(""), json!(""), steps);
    spec.stopped = "You stopped it. Start it again to carry on, or Remove it in Settings.".into();
    run_job(b, &cfg, spec, move |x| trainer_install(x, st.dir, m))
}

fn trainer_install(x: &Ctx, dir: PathBuf, m: Machine) -> Result<Value, String> {
    let b = x.b;
    let log_fn = page_log(&x.cfg, "teach");
    let log: Log = &log_fn;
    let t = trainer_table();
    let os = m.os();
    let win = os == "win";
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let env = trainer_env(b, &dir);
    let uv_dir = dir.join("uv");
    x.set("uv", "running", None);
    let arch_file = dir.join(uv_asset(os, &m.arch));
    download(b, &uv_url(os, &m.arch), &arch_file, "", 200e6, &x.stop, &mut |g, tot| {
        if tot > 0.0 {
            x.progress(5.0 * g / tot, None);
        }
    })?;
    std::fs::create_dir_all(&uv_dir).map_err(|e| e.to_string())?;
    let tar = tar_exe(&m);
    tool_run(&tar, &["-xf".into(), js::ps(&arch_file), "-C".into(), js::ps(&uv_dir)], &env, &x.stop, log, &|_| {})?;
    let uv = find_file(&uv_dir, &exe(&m, "uv"), 3).ok_or("uv didn't unpack where Bob expected it.")?;
    x.set("uv", "done", None);
    x.set("python", "running", None);
    let py = trainer_python(&dir, os);
    if win {
        // A private copy of the signed Python, so the libraries never land in the Python the voices use.
        let own = crate::workshop::own_python_exe(&x.cfg, os).ok_or("Bob's own Python isn't here yet. Get it in Settings first, then press Try again.")?;
        let to = py.parent().map(Path::to_path_buf).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&to);
        copy_dir(own.parent().unwrap_or(Path::new(".")), &to)?;
        if !js::exists(&py) {
            return Err("Bob's own Python didn't copy where he expected it. Press Try again.".into());
        }
    } else {
        tool_run(&uv, &["venv".into(), "--python".into(), js::string(t.get("python")), js::ps(&dir.join("venv"))], &env, &x.stop, log, &|_| {})?;
    }
    x.set("python", "done", None);
    x.set("libs", "running", None);
    x.progress(15.0, None);
    let cuda = os != "mac";
    let strs = |k: &str| -> Vec<String> { t[k].as_array().into_iter().flatten().map(|v| js::string(Some(v))).collect() };
    let mut args: Vec<String> = vec!["pip".into(), "install".into(), "--python".into(), js::ps(&py)];
    if cuda {
        args.extend(["--index-url".into(), js::string(t.get("torchIndex")), "--extra-index-url".into(), "https://pypi.org/simple".into(), "--index-strategy".into(), "unsafe-best-match".into()]);
    }
    let mut packages = strs("packages");
    if cuda {
        packages.extend(strs("cudaOnly"));
    }
    args.extend(packages.iter().cloned());
    let pc = std::cell::Cell::new(15.0f64);
    tool_run(&uv, &args, &env, &x.stop, log, &|l| {
        if jsre_test("Downloading|Prepared|Installed", "", l) {
            let next = 85f64.min(pc.get() + 1.0);
            pc.set(next);
            x.progress(next, Some(&format!("Get the training libraries: {}", js::slice(js::trim(l), 60))));
        }
    })?;
    if cuda && is_nvidia(&gpu_name(&m)) {
        // A torch that installed fine but can't see the card would only fail hours later, mid-lesson.
        if let Err(e) = tool_run(&py, &["-c".into(), js::string(t.get("cudaCheck"))], &env, &x.stop, log, &|_| {}) {
            if x.stopped() {
                return Err(e);
            }
            return Err(NO_CUDA.into());
        }
    }
    x.set("libs", "done", None);
    x.set("conv", "running", None);
    let src = dir.join("llama-src.tar.gz");
    download(b, &llama_src_url(), &src, "", 500e6, &x.stop, &mut |_, _| {})?;
    let lc = dir.join("llama.cpp");
    let _ = std::fs::remove_dir_all(&lc);
    std::fs::create_dir_all(&lc).map_err(|e| e.to_string())?;
    tool_run(&tar, &["-xzf".into(), js::ps(&src), "-C".into(), js::ps(&lc), "--strip-components=1".into()], &env, &x.stop, log, &|_| {})?;
    tool_run(&uv, &["pip".into(), "install".into(), "--python".into(), js::ps(&py), js::ps(&lc.join("gguf-py"))], &env, &x.stop, log, &|_| {})?;
    for f in [&arch_file, &src] {
        let _ = std::fs::remove_file(f);
    }
    let rel = py.strip_prefix(&dir).map(js::ps).unwrap_or_else(|_| js::ps(&py));
    write_json(
        &dir.join("trainer.json"),
        &json!({ "ok": true, "python": rel, "version": format!("uv {}, Python {}, llama.cpp {}", js::string(t.get("uv")), js::string(t.get("python")), js::string(t.get("llamacpp"))), "packages": packages, "at": js::num(crate::lab_play::now()) }),
    )
    .map_err(|e| e.to_string())?;
    x.set("conv", "done", None);
    let st = trainer_state(&x.cfg, &m);
    Ok(json!({ "trainer": { "ok": st.ok, "sizeGB": js::num(st.size_gb), "supported": st.supported } }))
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        let dest = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &dest)?;
        } else {
            std::fs::copy(&p, &dest).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// removeTrainer.
pub(crate) fn remove_trainer(b: &Brain) -> Result<Value, String> {
    if b.lab.job().is_some_and(|j| j.kind == "trainer" || j.kind == "teach") {
        return Err("The trainer is busy. Stop it first.".into());
    }
    let cfg = b.cfg();
    let dir = trainer_dir(&cfg);
    let agent = PathBuf::from(js::string_or_empty(get(&cfg, "agentDir")));
    let inside = dir.strip_prefix(&agent).is_ok_and(|r| !r.as_os_str().is_empty()) && !js::string_or_empty(get(&cfg, "agentDir")).is_empty();
    if !inside {
        return Err("The Trainer pack isn't where Bob put it, so he won't delete it.".into());
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(json!({ "removed": true }))
}

// ---------------------------------------------------------------- where things come from

fn https(v: &str) -> bool {
    jsre_test(r"^https:\/\/[^\s/$.?#][^\s]*$", "i", v)
}

const ARCHIVE: &str = r"\.(zip|tar|tar\.gz|tgz)(\?.*)?$";

/// decodeURIComponent of a link's last part (before any ?), as Node reads a name; the text as it is when it won't.
fn link_name(v: &str) -> String {
    let last = v.rsplit('/').next().unwrap_or("").split('?').next().unwrap_or("");
    let bytes = last.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 3 <= bytes.len() {
            if let Some(n) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| last.to_string())
}

fn strip_quotes(s: &str) -> String {
    let t = js::trim(s);
    let t = t.strip_prefix('"').unwrap_or(t);
    t.strip_suffix('"').unwrap_or(t).to_string()
}

fn push(out: &mut Value, k: &str, s: String) {
    if let Some(a) = out[k].as_array_mut() {
        a.push(json!(s));
    }
}

/// readBrainSource: { kind, name, paramsB, moe, license, repo, revision, folder, url, gguf, problems, notes } for a
/// brain here ("lab"), a .gguf or a folder ("local"), Hugging Face ("hf") or another link ("link").
pub(crate) fn read_brain_source(b: &Brain, s: &Value) -> Value {
    let kind = get(s, "kind").cloned().unwrap_or(Value::Null);
    let mut out = json!({ "kind": kind, "name": "", "paramsB": 0, "moe": false, "license": "", "repo": "", "revision": "", "folder": "", "url": "", "gguf": "", "problems": [], "notes": [] });
    let cfg = b.cfg();
    let from_gguf = |out: &mut Value, gguf: &str, name: Option<&str>| {
        let f = crate::lab_gguf::inspect(gguf, None).ok().flatten();
        let info = crate::engine::gguf::info(Path::new(gguf));
        out["gguf"] = json!(gguf);
        let fname = f.as_ref().map(|f| js::string_or_empty(f.get("name"))).unwrap_or_default();
        let base = crate::lab_plans::basename(gguf);
        let base = crate::agent::jsre::replace(r"\.gguf$", "i", &base, "");
        out["name"] = json!(name.filter(|n| !n.is_empty()).map(str::to_string).unwrap_or(if fname.is_empty() { base } else { fname }));
        out["paramsB"] = f.as_ref().and_then(|f| f.get("paramsB").filter(|p| truthy(Some(p))).cloned()).unwrap_or(json!(0));
        out["moe"] = json!(f.as_ref().is_some_and(|f| truthy(f.get("experts"))));
        let origin = info.map(|i| i.origin).unwrap_or_default();
        let r = if origin.is_empty() { None } else { parse_hf_ref(&origin, "model").ok().flatten() };
        let name = js::string(out.get("name"));
        match r.filter(|r| r["kind"] == "model") {
            Some(r) => {
                out["repo"] = r["repo"].clone();
                push(out, "notes", format!("{name}'s file says its full weights are {} on Hugging Face, so that's what is taught; the file here is used for the before score.", js::string(r.get("repo"))));
            }
            None => push(out, "problems", format!("A running file (.gguf) can't be taught directly, and {name}'s file doesn't say where its full weights are. Pick its original on Hugging Face, or a folder that has them.")),
        }
    };
    let token = || key_value(b, &cfg, "HF_TOKEN");
    match kind.as_str().unwrap_or("") {
        "lab" => {
            let id = js::string_or_empty(get(s, "id"));
            let Some(br) = lab_brains(&cfg, &b.machine).into_iter().find(|x| x["id"] == json!(id)) else {
                push(&mut out, "problems", "That brain isn't here any more.".into());
                return out;
            };
            from_gguf(&mut out, &js::string_or_empty(br.get("gguf")), br.get("name").and_then(Value::as_str));
            out["license"] = json!(js::string_or_empty(br.get("license").filter(|l| truthy(Some(l)))));
            out["labId"] = br["id"].clone();
            if js::string(out.get("repo")).is_empty() {
                // A brain made in the Lab: its file doesn't name an original, but the Lab remembers what it was made from.
                let made = js::read_json_strict(&lab_dir(&cfg).join("made.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default();
                let made_origin = made.iter().find(|m| m["id"] == br["id"]).map(|m| js::string_or_empty(m.get("origin"))).unwrap_or_default();
                let run_origin = b
                    .lab
                    .runs(&cfg)
                    .iter()
                    .find(|r| truthy(r.get("origin")) && (r.pointer("/files/gguf") == br.get("gguf") || format!("lab-{}", js::string_or_empty(r.get("slug"))) == js::string_or_empty(br.get("id"))))
                    .map(|r| js::string(r.get("origin")))
                    .unwrap_or_default();
                let origin = if made_origin.is_empty() { run_origin } else { made_origin };
                if !origin.is_empty() {
                    if let Some(a) = out["problems"].as_array_mut() {
                        a.retain(|x| !x.as_str().is_some_and(|t| t.contains("doesn't say where its full weights are")));
                    }
                    out["repo"] = json!(origin);
                    let name = js::string(out.get("name"));
                    push(&mut out, "notes", format!("{name} was made here from {origin}, and its own full weights weren't kept, so Bob teaches {origin} again; what {name} learned before isn't carried over. To build on it instead, teach from a folder of its full weights."));
                }
            }
            let repo = js::string(out.get("repo"));
            if !repo.is_empty() && !(js::number(out.get("paramsB")) >= 0.5) {
                if let Ok(Some(r)) = parse_hf_ref(&repo, "model") {
                    let i = hf_lookup(b.fetch.as_ref(), &r, &token());
                    if i["ok"] == json!(true) {
                        if truthy(i.get("paramsB")) {
                            out["paramsB"] = i["paramsB"].clone();
                        }
                        out["moe"] = json!(truthy(out.get("moe")) || truthy(i.get("moe")));
                        if !truthy(out.get("license")) {
                            out["license"] = json!(js::string_or_empty(i.get("license")));
                        }
                    }
                }
            }
            out
        }
        "local" => {
            let v = strip_quotes(&js::string_or_empty(get(s, "value")));
            let p = Path::new(&v);
            if v.is_empty() || !p.is_absolute() || !js::exists(p) {
                push(&mut out, "problems", "That path isn't on this replicant matrix. Paste the whole path.".into());
                return out;
            }
            if v.to_ascii_lowercase().ends_with(".gguf") {
                from_gguf(&mut out, &v, None);
                return out;
            }
            if !js::is_dir(p) || !js::exists(&p.join("config.json")) {
                push(&mut out, "problems", "That folder doesn't have a brain in it (a config.json and .safetensors files).".into());
                return out;
            }
            let cfgj = js::read_json_strict(&p.join("config.json")).unwrap_or(json!({}));
            let bytes: u64 = std::fs::read_dir(p).map(|r| r.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".safetensors")).map(|e| e.metadata().map(|m| m.len()).unwrap_or(0)).sum()).unwrap_or(0);
            if bytes == 0 {
                push(&mut out, "problems", "That folder has no .safetensors files, so there are no weights to teach.".into());
            }
            out["folder"] = json!(v);
            out["name"] = json!(crate::lab_plans::basename(&v));
            out["paramsB"] = js::num(js::round((bytes as f64 / 2.0 / 1e9) * 10.0) / 10.0);
            out["moe"] = json!(truthy(cfgj.get("num_experts")) || truthy(cfgj.get("num_local_experts")) || truthy(cfgj.get("n_routed_experts")));
            push(&mut out, "notes", "Size is read from the folder (as 16-bit weights).".into());
            out
        }
        "hf" => {
            let repo = js::string_or_empty(get(s, "repo").filter(|v| truthy(Some(v))));
            let rev = js::string_or_empty(get(s, "revision").filter(|v| truthy(Some(v))));
            let asked = if !repo.is_empty() {
                if rev.is_empty() {
                    repo
                } else {
                    format!("hf:{repo}@{rev}")
                }
            } else {
                js::string_or_empty(get(s, "ref").filter(|v| truthy(Some(v))))
            };
            let Some(r) = parse_hf_ref(&asked, "model").ok().flatten().filter(|r| r["kind"] == "model") else {
                push(&mut out, "problems", "That isn't a Hugging Face brain name or link Bob can read.".into());
                return out;
            };
            let i = hf_lookup(b.fetch.as_ref(), &r, &token());
            if i["ok"] != json!(true) {
                push(&mut out, "problems", js::string(i.get("error")));
                return out;
            }
            let repo = js::string(r.get("repo"));
            out["name"] = json!(repo.split('/').nth(1).unwrap_or(""));
            out["repo"] = json!(repo);
            out["revision"] = json!(js::string_or_empty(r.get("revision").filter(|v| truthy(Some(v)))));
            out["paramsB"] = i.get("paramsB").filter(|p| truthy(Some(p))).cloned().unwrap_or(json!(0));
            out["moe"] = json!(truthy(i.get("moe")));
            out["license"] = json!(js::string_or_empty(i.get("license").filter(|v| truthy(Some(v)))));
            if !truthy(i.get("weights")) {
                push(&mut out, "problems", format!("{repo} has no .safetensors weights on Hugging Face (it may be running files only). Teaching needs the full weights."));
            }
            out
        }
        "link" => {
            let v = js::trim(&js::string_or_empty(get(s, "value"))).to_string();
            if !https(&v) {
                push(&mut out, "problems", "A link has to start with https://.".into());
                return out;
            }
            if parse_hf_ref(&v, "model").ok().flatten().is_some_and(|r| r["kind"] == "model") {
                return read_brain_source(b, &json!({ "kind": "hf", "ref": v }));
            }
            if !jsre_test(ARCHIVE, "i", &v) {
                push(&mut out, "problems", "A link to a brain has to be an archive of its folder (.zip, .tar or .tar.gz) with the .safetensors files inside. A running file (.gguf) can't be taught.".into());
                return out;
            }
            let size = b.fetch.open("HEAD", &v, &[], &Cut::new()).ok().and_then(|o| o.header("content-length").map(js::str_number)).filter(|n| n.is_finite()).unwrap_or(0.0);
            out["url"] = json!(v);
            out["name"] = json!(crate::agent::jsre::replace(ARCHIVE, "i", &link_name(&v), ""));
            out["paramsB"] = if size > 0.0 { js::num(js::round((size / 2.0 / 1e9) * 10.0) / 10.0) } else { json!(0) };
            push(&mut out, "notes", if size > 0.0 { format!("The archive is {} GB; Bob reads its size as 16-bit weights.", nt(js::round(size / 1e9))) } else { "Bob couldn't read the archive's size, so he can't check the fit before it's downloaded.".into() });
            push(&mut out, "notes", "Bob can't check the licence of a brain from another link. Only use one you have the right to change.".into());
            out
        }
        _ => {
            push(&mut out, "problems", "Pick where the brain comes from.".into());
            out
        }
    }
}

/// readLessonSource: { kind, name, file, url, repo, hfFile, revision, license, count, problems, notes } for a Lab
/// lesson set ("set"), a .jsonl here ("local"), a Hugging Face dataset file ("hf") or another link ("link").
pub(crate) fn read_lesson_source(cfg: &Value, s: &Value) -> Value {
    let kind = get(s, "kind").cloned().unwrap_or(Value::Null);
    let lic = js::string_or_empty(get(s, "license").filter(|v| truthy(Some(v))));
    let mut out = json!({ "kind": kind, "name": "", "file": "", "url": "", "repo": "", "hfFile": "", "revision": "", "license": lic, "count": 0, "problems": [], "notes": [] });
    let count = |f: &Path| std::fs::read(f).map(|b| String::from_utf8_lossy(&b).split('\n').filter(|x| !js::trim(x).is_empty()).count()).unwrap_or(0);
    match kind.as_str().unwrap_or("") {
        "set" => {
            let id = js::string_or_empty(get(s, "id"));
            let Some(set) = lesson_sets(cfg).into_iter().find(|x| x["id"] == json!(id)) else {
                push(&mut out, "problems", "That lesson set isn't here any more.".into());
                return out;
            };
            out["name"] = set["name"].clone();
            out["file"] = set["file"].clone();
            out["count"] = set["count"].clone();
        }
        "local" => {
            let v = strip_quotes(&js::string_or_empty(get(s, "value")));
            let p = Path::new(&v);
            if v.is_empty() || !p.is_absolute() || !js::exists(p) || !v.to_ascii_lowercase().ends_with(".jsonl") {
                push(&mut out, "problems", "Pick a .jsonl lesson file on this replicant matrix (the whole path).".into());
                return out;
            }
            out["name"] = json!(crate::lab_plans::basename(&v));
            out["count"] = json!(count(p));
            out["file"] = json!(v);
        }
        "hf" => {
            let repo = js::string_or_empty(get(s, "repo").filter(|v| truthy(Some(v))));
            let asked = if !repo.is_empty() {
                let file = js::string_or_empty(get(s, "file").filter(|v| truthy(Some(v))));
                let rev = js::string_or_empty(get(s, "revision").filter(|v| truthy(Some(v))));
                format!("hf:datasets/{repo}{}{}", if file.is_empty() { String::new() } else { format!(":{file}") }, if rev.is_empty() { String::new() } else { format!("@{rev}") })
            } else {
                js::string_or_empty(get(s, "ref").filter(|v| truthy(Some(v))))
            };
            let Some(r) = parse_hf_ref(&asked, "dataset").ok().flatten().filter(|r| r["kind"] == "dataset") else {
                push(&mut out, "problems", "That isn't a Hugging Face dataset name or link Bob can read.".into());
                return out;
            };
            let file = js::string_or_empty(r.get("file").filter(|v| truthy(Some(v))));
            if file.is_empty() || !file.to_ascii_lowercase().ends_with(".jsonl") {
                push(&mut out, "problems", "Pick one .jsonl file from the dataset (Look it up lists them).".into());
                return out;
            }
            let repo = js::string(r.get("repo"));
            out["name"] = json!(format!("{repo}:{file}"));
            out["repo"] = json!(repo);
            out["hfFile"] = json!(file);
            out["revision"] = json!(js::string_or_empty(r.get("revision").filter(|v| truthy(Some(v)))));
            if lic.is_empty() {
                push(&mut out, "notes", "This dataset has no licence on its card, so keep what you make from it private.".into());
            }
        }
        "link" => {
            let v = js::trim(&js::string_or_empty(get(s, "value"))).to_string();
            if !https(&v) || !jsre_test(r"\.jsonl(\?.*)?$", "i", &v) {
                push(&mut out, "problems", "A link to lessons has to be https:// and end in .jsonl.".into());
                return out;
            }
            out["name"] = json!(link_name(&v));
            out["url"] = json!(v);
            push(&mut out, "notes", "Bob can't check the licence of lessons from another link. Only use ones you have the right to use.".into());
        }
        _ => push(&mut out, "problems", "Pick the lessons.".into()),
    }
    out
}

// ---------------------------------------------------------------- the plan

/// planTeach: where it goes, why, and what it costs in time and disk.
pub(crate) struct TeachPlan {
    pub name: String,
    pub slug: String,
    pub brain: Value,
    pub lessons: Value,
    pub fit: Value,
    pub where_: &'static str,
    pub epochs: u32,
    pub hours: Value,
    pub disk: Value,
    pub trainer: bool,
    pub way: &'static str,
    pub squeeze: String,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

/// Next to the engine's tools, or in Brain Engine's folder.
pub(crate) fn export_lora_path(cfg: &Value, m: &Machine) -> PathBuf {
    let q = tool(cfg, m, "llama-quantize").path;
    let own = q.parent().map(Path::to_path_buf).unwrap_or_default().join(exe(m, "llama-export-lora"));
    let be = PathBuf::from(js::string_or_empty(get(cfg, "agentDir"))).join("brain-engine").join(exe(m, "llama-export-lora"));
    if !js::exists(&own) && js::exists(&be) {
        be
    } else {
        own
    }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|x| js::string(Some(x))).collect()
}

pub(crate) fn plan_teach(b: &Brain, c: &Value) -> TeachPlan {
    let cfg = b.cfg();
    let m = &b.machine;
    let (mut problems, mut notes): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let raw = js::string_or_empty(get(c, "name").filter(|v| truthy(Some(v))));
    let cleaned: String = raw.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == ' ' || *ch == '.' || *ch == '-').collect();
    let name = js::slice(js::trim(&cleaned), 40);
    if name.is_empty() {
        problems.push("Give the new brain a name.".into());
    }
    let empty = json!({});
    let brain = read_brain_source(b, get(c, "brain").filter(|v| truthy(Some(v))).unwrap_or(&empty));
    let lessons = read_lesson_source(&cfg, get(c, "lessons").filter(|v| truthy(Some(v))).unwrap_or(&empty));
    let g = m.gpu.clone().unwrap_or(Value::Null);
    let card = {
        let a = js::number(get(&cfg, "gpuVramGB"));
        let bb = js::number(get(&cfg, "cardGB"));
        let cc = js::number(get(&g, "vramGB"));
        [a, bb, cc].into_iter().find(|x| *x != 0.0 && !x.is_nan()).unwrap_or(0.0)
    };
    let way = if get(c, "way") == Some(&json!("squeeze")) { "squeeze" } else { "lessons" };
    let squeeze = if way == "squeeze" {
        let asked = js::string_or_empty(get(c, "squeeze"));
        if SQUEEZE_TYPES.contains(&asked.as_str()) {
            asked
        } else {
            "Q4_K_M".into()
        }
    } else {
        String::new()
    };
    let direct = way == "squeeze" || get(c, "direct") == Some(&json!(true));
    let params = js::number(brain.get("paramsB"));
    let fit = teach_fit(&FitAsk {
        card_gb: card,
        params_b: params,
        moe: truthy(brain.get("moe")),
        os: m.os().into(),
        arch: m.arch.clone(),
        nvidia: is_nvidia(&js::string_or_empty(get(&g, "name"))),
        unified: truthy(get(&g, "unified")),
        sixteen: direct,
    });
    let where_ = if get(c, "where") == Some(&json!("rented")) || fit["here"] != json!(true) { "rented" } else { "here" };
    let ep = js::number(get(c, "epochs"));
    let epochs = if [1.0, 2.0, 3.0].contains(&ep) { ep as u32 } else { 1 };
    problems.extend(strs(&brain["problems"]));
    problems.extend(strs(&lessons["problems"]));
    notes.extend(strs(&brain["notes"]));
    notes.extend(strs(&lessons["notes"]));
    let lic = js::string_or_empty(brain.get("license"));
    if !lic.is_empty() && !jsre_test("apache|mit|bsd|cc-by|llama|qwen|gemma|openrail", "i", &lic) {
        notes.push(format!("{}'s licence is \"{lic}\". Read it before you share what you make.", js::string(brain.get("name"))));
    }
    let tr = trainer_state(&cfg, m);
    let (mut hours, mut disk) = (Value::Null, Value::Null);
    let p4 = if params == 0.0 || params.is_nan() { 4.0 } else { params };
    if where_ == "here" {
        if !tr.ok {
            problems.push(format!("Teaching here needs the Trainer pack (about {} GB). Get it first; Settings can remove it any time.", nt(tr.size_gb)));
        }
        let count = js::number(lessons.get("count"));
        if count > 0.0 {
            hours = js::num(0.1f64.max(js::round(((count * epochs as f64 * if direct { 2.0 } else { 1.0 }) / lessons_per_hour(params)) * 10.0) / 10.0));
        }
        let (mut work, mut keep) = teach_disk_gb(p4, !truthy(brain.get("folder")));
        if direct {
            work += (p4 * 2.0).ceil();
            keep += if way == "squeeze" { (p4 * 0.7).ceil() } else { 0.0 };
        }
        disk = json!({ "work": js::num(work), "keep": js::num(keep) });
        let d = lab_models_dir(&cfg);
        let _ = std::fs::create_dir_all(&d);
        if let Some(free) = (m.disk_free)(&d).map(|x| js::round(x as f64 / 1e9)) {
            if params != 0.0 && free < work + 5.0 {
                problems.push(format!("It needs about {} GB of disk while it works and there's {} GB free.", nt(work), nt(free)));
            }
        }
        for n in ["llama-quantize", "llama-server"] {
            let t = tool(&cfg, m, n);
            if !t.found {
                problems.push(format!("{} isn't in Bob's engine folder. Settings > Engines: the built-in engine has it.", crate::lab_run::base(&t.path)));
            }
        }
        if !direct && !js::exists(&export_lora_path(&cfg, m)) {
            problems.push(format!("{} isn't here; it folds the adapter into the new brain. It isn't in the built-in engine's download; it comes with Brain Engine, the Lab's engine (Settings > Engines: Brain Engine (test build)), from the build after this one.", exe(m, "llama-export-lora")));
        }
        if way == "squeeze" {
            notes.push(format!("Squeeze-aware: while it learns, every weight is rounded the way the {squeeze} file rounds it, and the brain learns to say what its full-size self says on these lessons (their answers aren't needed). Then Bob makes the plain {squeeze} and the squeeze-aware {squeeze}, and compares both with the full-size brain."));
            if !tool(&cfg, m, "llama-perplexity").found {
                notes.push(format!("{} isn't in Bob's engine folder, so the comparison uses the Quick quiz alone.", exe(m, "llama-perplexity")));
            }
        } else {
            notes.push("What it can't do here: learn from a teacher's odds (that's the rented heal, which needs the teacher loaded too), heal a cut big brain, or teach anything over the fit line. Those go rented, with the same lessons.".into());
        }
    } else {
        if way == "squeeze" {
            problems.push("Squeeze-aware teaching runs here for now, on a brain that fits the card at 16-bit. The Forge doesn't do it yet.".into());
        }
        let repo = js::string_or_empty(brain.get("repo"));
        if repo.is_empty() {
            problems.push("Teaching rented downloads the brain on the rented card, so it has to be on Hugging Face. Pick it by its Hugging Face name.".into());
        }
        if lessons["kind"] == json!("link") {
            problems.push("For a rented run, use a lesson set here or a Hugging Face dataset; a lesson file from another link isn't sent.".into());
        }
        // The Forge's trainer loads Qwen3.5/3.6 mixture-of-experts brains by name; others fail at load.
        if !repo.is_empty() && !(truthy(brain.get("moe")) && jsre_test(r"qwen3\.[56]|qwen35", "i", &repo)) {
            problems.push(format!("The Forge only teaches Qwen3.5 and 3.6 mixture-of-experts brains for now, and {} isn't one. Teach it here if it fits, or pick one of those.", js::string(brain.get("name"))));
        }
        notes.push("Rented: Bob saves this as a Forge plan with the caps at 0. Open it in the Forge tab, type the hours and dollars you'll allow, and the purchase card starts it. Nothing is rented from here.".into());
    }
    TeachPlan { slug: slug_of(Some(&json!(name))), name, brain, lessons, fit, where_, epochs, hours, disk, trainer: tr.ok, way, squeeze, problems, notes }
}

/// POST /api/lab/teach/plan.
fn plan_view(p: &TeachPlan) -> Value {
    let br = &p.brain;
    json!({
        "where": p.where_, "fit": p.fit, "hours": p.hours, "disk": p.disk, "trainer": p.trainer, "way": p.way, "squeeze": p.squeeze,
        "brain": { "name": br["name"], "paramsB": br["paramsB"], "moe": br["moe"], "license": br["license"], "repo": br["repo"] },
        "lessons": { "name": p.lessons["name"], "count": p.lessons["count"] }, "problems": p.problems, "notes": p.notes,
    })
}

// ---------------------------------------------------------------- Teach it here

/// quizFile: the Quick quiz on a brain file, on its own Lab server.
pub(crate) fn quiz_file(b: &Brain, cfg: &Value, gguf: &str, stop: &Signal) -> Result<Value, String> {
    let log_fn = page_log(cfg, "teach");
    let exe = tool(cfg, &b.machine, "llama-server").path;
    let srv = start_server(&exe, gguf, Serve::default(), &child_env(b), stop, &log_fn)?;
    let a = crate::lab_quiz::Asker { port: srv.port, stop, gen: None, repeat: 0 };
    crate::lab_quiz::run_quiz(&a, crate::lab_quiz::QuizOpts { on_step: &mut |_, _| {}, log: None })
}

/// Paths and programs a teaching run uses.
pub(crate) struct Run<'a> {
    pub b: &'a Brain,
    pub cfg: &'a Value,
    pub tr: &'a Trainer,
    pub env: &'a [(String, String)],
    pub stop: &'a Signal,
    pub log: Log<'a>,
}

impl Run<'_> {
    fn py(&self, args: Vec<String>, on_line: &dyn Fn(&str)) -> Result<String, String> {
        tool_run(&self.tr.python, &args, self.env, self.stop, self.log, on_line)
    }
    fn quantize(&self, from: &Path, to: &Path, ty: &str) -> Result<String, String> {
        let q = tool(self.cfg, &self.b.machine, "llama-quantize").path;
        tool_run(&q, &[js::ps(from), js::ps(to), ty.into()], self.env, self.stop, self.log, &|_| {})
    }
}

/// fetchBase: the full weights to teach: a folder here, or fetched from Hugging Face or a link into the work folder.
/// Gives the folder that holds config.json.
pub(crate) fn fetch_base(r: &Run, brain: &Value, work: &Path, progress: &dyn Fn(f64)) -> Result<PathBuf, String> {
    let folder = js::string_or_empty(brain.get("folder"));
    if !folder.is_empty() {
        return Ok(PathBuf::from(folder));
    }
    let repo = js::string_or_empty(brain.get("repo"));
    if !repo.is_empty() {
        let base = work.join("base");
        // The person's own Hugging Face key reaches the download helper only, as HF_TOKEN.
        let token = key_value(r.b, r.cfg, "HF_TOKEN");
        let mut env = r.env.to_vec();
        if !token.is_empty() && !env.iter().any(|(k, _)| k == "HF_TOKEN") {
            env.push(("HF_TOKEN".into(), token));
        }
        tool_run(&r.tr.python, &[js::ps(&r.tr.dir.join("fetch.py")), repo, js::string_or_empty(brain.get("revision")), js::ps(&base)], &env, r.stop, r.log, &|_| {})?;
        return Ok(base);
    }
    let url = js::string_or_empty(brain.get("url"));
    if !url.is_empty() {
        let a = work.join("brain-archive");
        download(r.b, &url, &a, "", 200e9, r.stop, &mut |g, t| {
            if t > 0.0 {
                progress(10.0 * g / t);
            }
        })?;
        let base = work.join("base");
        std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
        tool_run(&tar_exe(&r.b.machine), &["-xf".into(), js::ps(&a), "-C".into(), js::ps(&base)], r.env, r.stop, r.log, &|_| {})?;
        let _ = std::fs::remove_file(&a);
        let at = find_file(&base, "config.json", 3).ok_or("The archive has no config.json, so it isn't a brain's folder.")?;
        return Ok(at.parent().map(Path::to_path_buf).unwrap_or(base));
    }
    Ok(PathBuf::new())
}

/// foldFull: a whole brain folder into running files: one 16-bit file, then each (out, type), then the 16-bit file goes.
pub(crate) fn fold_full(r: &Run, dir: &Path, outs: &[(PathBuf, String)], work: &Path, tag: &str) -> Result<(), String> {
    let f16 = work.join(format!("{tag}-f16.gguf"));
    r.py(vec![js::ps(&r.tr.dir.join("llama.cpp").join("convert_hf_to_gguf.py")), js::ps(dir), "--outfile".into(), js::ps(&f16), "--outtype".into(), "f16".into()], &|_| {})?;
    for (out, ty) in outs {
        r.quantize(&f16, out, ty)?;
    }
    let _ = std::fs::remove_file(&f16);
    Ok(())
}

/// foldAdapter: the taught adapter into a new brain file (Q4_K_M), and a before file when the brain had no running
/// file here. The big in-between files and downloaded weights are removed.
pub(crate) fn fold_adapter(r: &Run, p: &TeachPlan, work: &Path, base: &Path, adapter: &Path, progress: &dyn Fn(f64)) -> Result<(PathBuf, PathBuf), String> {
    let conv = r.tr.dir.join("llama.cpp");
    let f16 = work.join("base-f16.gguf");
    let lora = work.join("adapter.gguf");
    let merged = work.join("taught-f16.gguf");
    let before = work.join(format!("{}-before-Q4_K_M.gguf", p.slug));
    let after = work.join(format!("{}-Q4_K_M.gguf", p.slug));
    r.py(vec![js::ps(&conv.join("convert_hf_to_gguf.py")), js::ps(base), "--outfile".into(), js::ps(&f16), "--outtype".into(), "f16".into()], &|_| {})?;
    r.py(vec![js::ps(&conv.join("convert_lora_to_gguf.py")), js::ps(adapter), "--base".into(), js::ps(base), "--outfile".into(), js::ps(&lora), "--outtype".into(), "f16".into()], &|_| {})?;
    tool_run(&export_lora_path(r.cfg, &r.b.machine), &["-m".into(), js::ps(&f16), "--lora".into(), js::ps(&lora), "-o".into(), js::ps(&merged)], r.env, r.stop, r.log, &|_| {})?;
    progress(85.0);
    if js::string_or_empty(p.brain.get("gguf")).is_empty() {
        r.quantize(&f16, &before, "Q4_K_M")?;
    }
    r.quantize(&merged, &after, "Q4_K_M")?;
    for f in [&f16, &merged] {
        let _ = std::fs::remove_file(f);
    }
    if !js::string_or_empty(p.brain.get("repo")).is_empty() && base.starts_with(work) {
        // Weights downloaded here; Hugging Face keeps them.
        let _ = std::fs::remove_dir_all(work.join("base"));
    }
    Ok((before, after))
}

fn size_gb(f: &Path) -> f64 {
    std::fs::metadata(f).map(|m| js::round((m.len() as f64 / 1e9) * 10.0) / 10.0).unwrap_or(0.0)
}

/// startTeach.
pub(crate) fn start_teach(b: &Brain, c: &Value, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan_teach(b, c);
    if p.where_ != "here" {
        return Err(if p.way == "squeeze" { p.problems.first().cloned().unwrap_or_default() } else { "This one goes rented. Use \"Save as a Forge plan\".".into() });
    }
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let bname = js::string(p.brain.get("name"));
    let lname = js::string(p.lessons.get("name"));
    let hours = if truthy(Some(&p.hours)) { format!(" (about {} h)", js::string(Some(&p.hours))) } else { String::new() };
    let steps: Vec<(String, String)> = if p.way == "squeeze" {
        vec![
            ("brain".into(), format!("Get {bname}'s full weights")),
            ("lessons".into(), format!("Get the lessons ({lname})")),
            ("teach".into(), format!("Teach it squeeze-aware for {}{hours}", p.squeeze)),
            ("fold".into(), format!("Make the plain and the squeeze-aware {} files", p.squeeze)),
            ("quiz".into(), "Compare both with the full-size brain".into()),
        ]
    } else {
        vec![
            ("brain".into(), format!("Get {bname}'s full weights")),
            ("lessons".into(), format!("Get the lessons ({lname})")),
            ("teach".into(), format!("Teach the adapter{hours}")),
            ("fold".into(), "Fold it into a new brain file".into()),
            ("quiz".into(), "Quick quiz, before and after".into()),
        ]
    };
    let from = js::string_or_empty(p.brain.get("labId").filter(|v| truthy(Some(v))));
    let mut spec = Spec::new("teach", p.name.clone(), json!(from), json!(bname), steps);
    spec.stopped = "You stopped it. Nothing was put into Bob; the work folder is kept until you delete it.".into();
    run_job(b, &cfg, spec, move |x| teach_work(x, p))
}

fn teach_work(x: &Ctx, p: TeachPlan) -> Result<Value, String> {
    let b = x.b;
    let cfg = x.cfg.clone();
    let tr = trainer_state(&cfg, &b.machine);
    let log_fn = page_log(&cfg, "teach");
    let log: Log = &log_fn;
    let work = lab_models_dir(&cfg).join("teach").join(&p.slug);
    let env = trainer_env(b, &tr.dir);
    b.lab.update(&cfg, &x.id, |r| {
        r["slug"] = json!(format!("teach-{}", p.slug));
        r["origin"] = json!(js::string_or_empty(p.brain.get("repo")));
    });
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    write_scripts(&tr.dir)?;
    let r = Run { b, cfg: &cfg, tr: &tr, env: &env, stop: &x.stop, log };
    x.set("brain", "running", None);
    let base = fetch_base(&r, &p.brain, &work, &|pc| x.progress(pc, None))?;
    x.set("brain", "done", None);
    x.set("lessons", "running", None);
    let mut lessons_file = PathBuf::from(js::string_or_empty(p.lessons.get("file")));
    let repo = js::string_or_empty(p.lessons.get("repo"));
    if !repo.is_empty() {
        lessons_file = work.join("lessons.jsonl");
        let rev = js::string_or_empty(p.lessons.get("revision"));
        let file: Vec<String> = js::string(p.lessons.get("hfFile")).split('/').map(encode_uri_component).collect();
        let url = format!("https://huggingface.co/datasets/{repo}/resolve/{}/{}", encode_uri_component(if rev.is_empty() { "main" } else { &rev }), file.join("/"));
        download(b, &url, &lessons_file, &key_value(b, &cfg, "HF_TOKEN"), 4e9, &x.stop, &mut |_, _| {})?;
    }
    let url = js::string_or_empty(p.lessons.get("url"));
    if !url.is_empty() {
        lessons_file = work.join("lessons.jsonl");
        download(b, &url, &lessons_file, "", 4e9, &x.stop, &mut |_, _| {})?;
    }
    x.set("lessons", "done", None);
    x.set("teach", "running", None);
    if p.way == "squeeze" {
        return squeeze_run(x, &r, &p, &base, &lessons_file, &work);
    }
    let adapter = work.join("adapter");
    let last_loss = std::cell::Cell::new(None::<f64>);
    let (skipped, learned) = (std::cell::Cell::new(0u64), std::cell::Cell::new(0u64));
    r.py(
        vec![js::ps(&tr.dir.join("teach.py")), "--base".into(), js::ps(&base), "--lessons".into(), js::ps(&lessons_file), "--out".into(), js::ps(&adapter), "--epochs".into(), p.epochs.to_string()],
        &|l| read_line(l, x, 60.0, "Teach the adapter: lesson", &last_loss, &skipped, &learned, &std::cell::Cell::new(None)),
    )?;
    x.set("teach", "done", None);
    x.set("fold", "running", None);
    let (before, after) = fold_adapter(&r, &p, &work, &base, &adapter, &|pc| x.progress(pc, None))?;
    x.set("fold", "done", None);
    x.set("quiz", "running", None);
    let start_file = js::string_or_empty(p.brain.get("gguf"));
    let before_file = if start_file.is_empty() { js::ps(&before) } else { start_file };
    let was = match quiz_file(b, &cfg, &before_file, &x.stop) {
        Ok(v) => Some(v),
        Err(e) if x.stopped() => return Err(e),
        Err(e) => {
            log(&format!("before quiz: {e}"));
            None
        }
    };
    let now = quiz_file(b, &cfg, &js::ps(&after), &x.stop)?;
    x.set("quiz", "done", None);
    let size = size_gb(&after);
    let after_s = b.machine.path_text(&after);
    let before_s = before_file.clone();
    b.lab.update(&cfg, &x.id, |r| {
        r["files"] = json!({ "gguf": after_s });
        r["sizeGB"] = js::num(size);
        r["before"] = json!(before_s);
    });
    let lname = p.lessons["name"].clone();
    write_json(
        &work.join("teach.json"),
        &json!({ "name": p.name, "from": p.brain["name"], "repo": p.brain["repo"], "lessons": [lname], "learned": learned.get(), "skipped": skipped.get(), "epochs": p.epochs, "madeHere": true, "before": was.as_ref().map(|w| w["score"].clone()).unwrap_or(Value::Null), "after": now["score"], "at": js::num(crate::lab_play::now()) }),
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({
        "made": { "score": now["score"], "tps": now["tps"] }, "from": was.map(|w| json!({ "score": w["score"] })).unwrap_or(Value::Null), "sizeGB": js::num(size), "madeHere": true,
        "lessons": [lname], "learned": learned.get(), "skipped": skipped.get(), "loss": last_loss.get().map(js::num).unwrap_or(Value::Null),
    }))
}

/// teach.py's lines: "progress d n", "loss x", "skipped n", "drift plain aware", "done n".
#[allow(clippy::too_many_arguments)]
fn read_line(l: &str, x: &Ctx, span: f64, what: &str, loss: &std::cell::Cell<Option<f64>>, skipped: &std::cell::Cell<u64>, learned: &std::cell::Cell<u64>, drift: &std::cell::Cell<Option<(f64, f64)>>) {
    let w: Vec<&str> = l.split_whitespace().collect();
    let n = |i: usize| w.get(i).and_then(|s| s.parse::<f64>().ok());
    match w.first().copied() {
        Some("progress") if l.starts_with("progress ") => {
            if let (Some(d), Some(t)) = (n(1), n(2)) {
                let ls = loss.get().map(|v| format!(", loss {}", nt(v))).unwrap_or_default();
                x.progress(15.0 + (span * d) / t, Some(&format!("{what} {} of {}{ls}", nt(d), nt(t))));
            }
        }
        Some("loss") if l.starts_with("loss ") => {
            if let Some(v) = n(1) {
                loss.set(Some(v));
            }
        }
        Some("skipped") if l.starts_with("skipped ") => {
            if let Some(v) = n(1) {
                skipped.set(v as u64);
            }
        }
        Some("drift") if l.starts_with("drift ") => {
            if let (Some(a), Some(c)) = (n(1), n(2)) {
                drift.set(Some((a, c)));
            }
        }
        Some("done") if l.starts_with("done ") => {
            if let Some(v) = n(1) {
                learned.set(v as u64);
            }
        }
        _ => {}
    }
}

/// squeezeRun: teach.py --direct --squeeze, then the plain and the squeeze-aware files at the same size, both
/// compared with the full-size brain (Q8_0 stands in for it): surprise on ordinary English, and the Quick quiz.
fn squeeze_run(x: &Ctx, r: &Run, p: &TeachPlan, base: &Path, lessons_file: &Path, work: &Path) -> Result<Value, String> {
    let b = x.b;
    let cfg = r.cfg;
    let taught = work.join("taught");
    let last_loss = std::cell::Cell::new(None::<f64>);
    let (skipped, learned) = (std::cell::Cell::new(0u64), std::cell::Cell::new(0u64));
    let drift = std::cell::Cell::new(None::<(f64, f64)>);
    r.py(
        vec![
            js::ps(&r.tr.dir.join("teach.py")),
            "--base".into(),
            js::ps(base),
            "--lessons".into(),
            js::ps(lessons_file),
            "--out".into(),
            js::ps(&taught),
            "--epochs".into(),
            p.epochs.to_string(),
            "--direct".into(),
            "--squeeze".into(),
            p.squeeze.clone(),
            "--lr".into(),
            "3e-4".into(),
        ],
        &|l| read_line(l, x, 55.0, "Teach it squeeze-aware: step", &last_loss, &skipped, &learned, &drift),
    )?;
    x.set("teach", "done", None);
    x.set("fold", "running", None);
    let full = work.join(format!("{}-full-Q8_0.gguf", p.slug));
    let plain = work.join(format!("{}-plain-{}.gguf", p.slug, p.squeeze));
    let aware = work.join(format!("{}-{}.gguf", p.slug, p.squeeze));
    fold_full(r, base, &[(full.clone(), "Q8_0".into()), (plain.clone(), p.squeeze.clone())], work, "base")?;
    x.progress(80.0, None);
    fold_full(r, &taught, &[(aware.clone(), p.squeeze.clone())], work, "taught")?;
    let _ = std::fs::remove_dir_all(&taught);
    if !js::string_or_empty(p.brain.get("repo")).is_empty() && base.starts_with(work) {
        let _ = std::fs::remove_dir_all(work.join("base"));
    }
    x.set("fold", "done", None);
    x.set("quiz", "running", None);
    let mut surprise = json!({ "full": null, "plain": null, "aware": null });
    let pt = tool(cfg, &b.machine, "llama-perplexity");
    if pt.found {
        let text = work.join("surprise.txt");
        let texts = &crate::lab_quiz::tables()["ladder"]["texts"];
        std::fs::write(&text, js::string(texts.get("score"))).map_err(|e| e.to_string())?;
        for (k, f) in [("full", &full), ("plain", &plain), ("aware", &aware)] {
            match crate::lab_quality::surprise(&pt.path, f, &text, r.env, &x.stop, r.log) {
                Ok(v) => surprise[k] = v.map(js::num).unwrap_or(Value::Null),
                Err(e) if x.stopped() => return Err(e),
                Err(e) => (r.log)(&format!("perplexity: {e}")),
            }
        }
    }
    let was = match quiz_file(b, cfg, &js::ps(&plain), &x.stop) {
        Ok(v) => Some(v),
        Err(e) if x.stopped() => return Err(e),
        Err(e) => {
            (r.log)(&format!("plain quiz: {e}"));
            None
        }
    };
    let now = quiz_file(b, cfg, &js::ps(&aware), &x.stop)?;
    x.set("quiz", "done", None);
    let size = size_gb(&aware);
    let (aware_s, plain_s) = (b.machine.path_text(&aware), b.machine.path_text(&plain));
    b.lab.update(cfg, &x.id, |rr| {
        rr["files"] = json!({ "gguf": aware_s });
        rr["sizeGB"] = js::num(size);
        rr["before"] = json!(plain_s);
    });
    let squeeze = json!({ "type": p.squeeze, "drift": drift.get().map(|(a, c)| json!({ "plain": js::num(a), "aware": js::num(c) })).unwrap_or(Value::Null), "surprise": surprise });
    let lname = p.lessons["name"].clone();
    write_json(
        &work.join("teach.json"),
        &json!({ "name": p.name, "from": p.brain["name"], "repo": p.brain["repo"], "lessons": [lname], "way": "squeeze", "squeeze": squeeze, "learned": learned.get(), "epochs": p.epochs, "madeHere": true, "before": was.as_ref().map(|w| w["score"].clone()).unwrap_or(Value::Null), "after": now["score"], "at": js::num(crate::lab_play::now()) }),
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({
        "made": { "score": now["score"], "tps": now["tps"] }, "from": was.map(|w| json!({ "score": w["score"] })).unwrap_or(Value::Null), "sizeGB": js::num(size), "madeHere": true,
        "lessons": [lname], "learned": learned.get(), "skipped": 0, "loss": last_loss.get().map(js::num).unwrap_or(Value::Null), "squeeze": squeeze,
    }))
}

// ---------------------------------------------------------------- Use in Bob, and the rented plan

/// useTaught: the Lab's own Use in Bob, then the brain's card marked "made here" with the lesson set it learned from.
pub(crate) fn use_taught(b: &Brain, c: &Call, run_id: &str) -> Reply {
    let cfg = b.cfg();
    let Some(r) = b.lab.runs(&cfg).into_iter().find(|x| x["id"] == json!(run_id) && x["kind"] == json!("teach")) else {
        return Reply::err(400, "That isn't a brain taught here.");
    };
    let call = Call { body: Some(json!({ "run": run_id })), ..c.clone() };
    let out = crate::lab_jobs::use_run(b, &call);
    if out.status != 200 {
        return out;
    }
    let file = lab_dir(&cfg).join("made.json");
    let mut list = js::read_json_strict(&file).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let mid = format!("lab-{}", js::string_or_empty(r.get("slug")));
    if let Some(e) = list.iter_mut().find(|m| m["id"] == json!(mid)) {
        let lessons = r.pointer("/report/lessons").cloned().filter(|v| v.is_array()).unwrap_or(json!([]));
        let joined = strs(&lessons).join(", ");
        e["madeHere"] = json!(true);
        e["origin"] = json!(js::string_or_empty(r.get("origin")));
        e["lessons"] = lessons;
        let what = js::string_or_empty(e.get("what"));
        e["what"] = json!(js::trim(&format!("Taught here from {} with {joined}. {what}", js::string(r.get("fromName")))));
        if write_json(&file, &Value::Array(list)).is_err() {
            return Reply::err(500, "made.json couldn't be written.");
        }
    }
    out
}

/// saveTeachPlan: a Forge plan for the Forge tab's form (caps 0, never started from here).
pub(crate) fn save_teach_plan(b: &Brain, c: &Value) -> Result<Value, String> {
    let mut c2 = c.clone();
    if !c2.is_object() {
        c2 = json!({});
    }
    c2["where"] = json!("rented");
    let p = plan_teach(b, &c2);
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    let raw = js::string_or_empty(get(c, "nickname").filter(|v| truthy(Some(v))));
    let cleaned: String = raw.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == ' ' || *ch == '.' || *ch == '-').collect();
    let nick = js::slice(js::trim(&cleaned), 24);
    let l = &p.lessons;
    let mut plan = Map::new();
    plan.insert("run".into(), json!(p.slug));
    plan.insert("template".into(), json!("teach-it"));
    plan.insert("note".into(), json!(format!("Teach it (rented) from the Lab: {} learns {}, adapter only, no cut.", js::string(p.brain.get("name")), js::string(l.get("name")))));
    plan.insert("teacher".into(), p.brain["repo"].clone());
    if truthy(p.brain.get("revision")) {
        plan.insert("teacher_revision".into(), p.brain["revision"].clone());
    }
    if truthy(p.brain.get("license")) {
        plan.insert("teacher_license".into(), p.brain["license"].clone());
    }
    let count = js::number(l.get("count"));
    let per = lessons_per_hour(js::number(p.brain.get("paramsB")));
    let hours = 1f64.max((((if count > 0.0 { count } else { 1000.0 }) * p.epochs as f64) / (per * 4.0)).ceil());
    plan.insert("train_teacher".into(), json!({ "name": p.slug, "nickname": if nick.is_empty() { p.name.clone() } else { nick }, "hours": js::num(hours), "experts": "lora", "epochs": p.epochs }));
    plan.insert("odds".into(), json!(false));
    let repo = js::string_or_empty(l.get("repo"));
    if !repo.is_empty() {
        let lic = js::string_or_empty(l.get("license"));
        let mut e = json!({ "repo": repo, "file": l["hfFile"] });
        if truthy(l.get("revision")) {
            e["revision"] = l["revision"].clone();
        }
        e["license"] = json!(lic);
        if lic.is_empty() {
            e["private_only"] = json!(true);
        }
        plan.insert("hf_lessons".into(), json!([e]));
    } else {
        // extra_lessons are plain paths: a Lab set's folder (lessons.jsonl + toolsets.json) or the .jsonl.
        let file = PathBuf::from(js::string_or_empty(l.get("file")));
        let at = if l["kind"] == json!("set") { file.parent().map(Path::to_path_buf).unwrap_or_default() } else { file };
        plan.insert("extra_lessons".into(), json!([js::ps(&js::resolve(&at))]));
    }
    plan.insert("rungs".into(), json!([]));
    plan.insert("hours_max".into(), json!(0));
    plan.insert("dollars_max".into(), json!(0));
    let plan = Value::Object(plan);
    let dir = lab_dir(&b.cfg()).join("forge-plans");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{}.json", p.slug));
    write_json(&file, &plan).map_err(|e| e.to_string())?;
    let mut shown = plan.clone();
    if let Some(a) = shown.get_mut("extra_lessons").and_then(Value::as_array_mut) {
        for x in a.iter_mut() {
            *x = json!(crate::lab_plans::basename(&js::string(Some(x))));
        }
    }
    Ok(json!({ "file": format!("{}.json", p.slug), "plan": shown, "line": format!("Saved as the Forge plan \"{}\". Open the Forge tab, pick it, and type the hours (at least {}) and dollars you'll allow; the purchase card starts it. Nothing is rented yet.", p.slug, nt(hours + 2.0)) }))
}

// ---------------------------------------------------------------- the routes (lab-teach.js teachRoute)

/// POST /api/lab/teach/*.
pub fn teach_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Teaching can only be started on this replicant matrix itself for now.");
    }
    let bd = body(c);
    let unload = get(&bd, "unload") == Some(&json!(true));
    match c.path.as_str() {
        "/api/lab/teach/plan" => Reply::ok(plan_view(&plan_teach(b, &bd))),
        "/api/lab/teach/start" => reply(start_teach(b, &bd, unload)),
        "/api/lab/teach/rented" => reply(save_teach_plan(b, &bd)),
        "/api/lab/teach/use" => use_taught(b, c, &js::string_or_empty(get(&bd, "id").filter(|v| truthy(Some(v))))),
        "/api/lab/teach/trainer" => reply(start_trainer_install(b)),
        "/api/lab/teach/trainer/remove" => reply(remove_trainer(b)),
        _ => Reply::err(404, "no"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(card: f64, params: f64, moe: bool) -> Value {
        teach_fit(&FitAsk { card_gb: card, params_b: params, moe, os: "win".into(), arch: "x64".into(), nvidia: true, ..FitAsk::default() })
    }

    #[test]
    fn the_fit_rule_as_node() {
        assert_eq!(fit(16.0, 8.0, false)["why"], "With 16 GB on the card, Bob can teach a brain up to about 9 billion weights here. This one has 8 billion, so it fits.");
        assert_eq!(fit(16.0, 20.0, true)["here"], false);
        assert_eq!(fit(16.0, 0.0, false)["why"], "With 16 GB on the card, Bob can teach a brain up to about 9 billion weights here. Bob doesn't know this brain's size yet, so look it up first.");
        assert_eq!(fit(4.0, 1.0, false)["why"], "4 GB of graphics memory is too little to teach even a small brain. It goes rented.");
        assert_eq!(fit(0.0, 1.0, false)["why"], "There's no graphics card here the trainer can use, so it goes rented.");
        let s = teach_fit(&FitAsk { card_gb: 16.0, params_b: 4.0, os: "linux".into(), arch: "x64".into(), nvidia: true, sixteen: true, ..FitAsk::default() });
        assert_eq!(s["limitB"], 4.5);
        let mac = teach_fit(&FitAsk { card_gb: 32.0, params_b: 7.0, os: "mac".into(), arch: "arm64".into(), unified: true, ..FitAsk::default() });
        assert_eq!(mac["why"], "With 32 GB shared with the Mac, Bob can teach a brain up to about 9 billion weights here (16-bit on a Mac). This one has 7 billion, so it fits.");
        let pi = teach_fit(&FitAsk { card_gb: 8.0, params_b: 1.0, os: "linux".into(), arch: "arm64".into(), nvidia: true, ..FitAsk::default() });
        assert_eq!(pi["here"], false);
        assert_eq!(lessons_per_hour(4.0), 2000.0);
        assert_eq!(lessons_per_hour(0.0), 2000.0);
        assert_eq!(lessons_per_hour(100.0), 150.0);
        assert_eq!(teach_disk_gb(4.0, true), (30.0, 6.0));
    }

    #[test]
    fn names_from_links() {
        assert_eq!(link_name("https://x.org/a/My%20Brain.tar.gz?x=1"), "My Brain.tar.gz");
        assert_eq!(link_name("https://x.org/l.jsonl"), "l.jsonl");
        assert!(blocked_words("os error 4551".into()).starts_with("Windows Smart App Control"));
        assert_eq!(blocked_words("other".into()), "other");
    }
}
