// The llama-server command line and environment, built exactly as Bob's src/llamacpp.js does (buildArgs, and the
// environment part of startEngineNow). Lamplight carries over unchanged: the same flags, the same keys, in the same
// order, from the same settings. tests/engine_args.rs runs Bob's own code on the same fixtures and compares.
//
// What Node reads from the computer while building comes in as `Facts` (memory, processors, what the engine's --help
// says), and what Node's engine object remembers between loads comes in as `Memory`, so the builder itself never
// reads the computer beyond the brain files and the engine's marker files beside it, as Node does.
//
// Brains on built-in graphics (sharedGraphics) are placed by apu_fit.rs, as Bob's apuFit does right after buildArgs;
// GUPPI's smaller reading steps come from step_fit.rs. Not ported yet (the builder says so instead of guessing; the
// load stays Node's until they are): the second brain's place, Bob-Net spreading, and brains found only through Bob's
// catalogue.

use super::extras::{self as x, has, has_any, sv, Caps, Env, Speeds};
use super::{gguf, parts};
use super::js::{at, int, is_true, js_num, js_str, num, pos_int, strings, truthy};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const DEFAULT_CTX: u64 = 32768;
pub const CACHE_REUSE: u64 = 256;

/// What Node reads from the computer while it builds a start.
#[derive(Debug, Clone)]
pub struct Facts {
    /// os.freemem()
    pub free_ram: f64,
    /// What a container's memory limit leaves (containerFreeBytes; infinite outside one).
    pub container_free: f64,
    pub total_ram: f64,
    pub cpus: usize,
    pub cpu_model: String,
    pub arm: bool,
    /// process.platform: linux, win32, darwin, android.
    pub platform: String,
    /// What the engine's --help offers for the chat memory (kvCaps).
    pub caps: Caps,
    /// The engine's --help text, for the load flag when no marker names the build (None: not asked or no answer).
    pub help: Option<String>,
    /// The engine's --version text ("version: 12617 (a60927d)"), for the build number when no marker names it.
    pub version: Option<String>,
    /// The container's processor limit (containerCpus), when there is one.
    pub container_limit: Option<i64>,
    /// What the battery watch last saw (Laptop mode).
    pub on_battery: bool,
    /// Bob's chat templates (src/templates).
    pub template_dir: PathBuf,
}

/// GUPPI's calibration for this brain on this PC (guppi-profile.js), as the engine uses it.
#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub fit_target_mib: f64,
    pub ub_cap: f64,
    pub cpu_moe: Option<i64>,
    pub wddm_budget: bool,
    pub keep_bob: bool,
    pub cap: f64,
    pub fill_spare_mib: f64,
}

/// What the engine remembers between loads (Node keeps these on its LlamaCpp object).
#[derive(Debug, Clone, Default)]
pub struct Memory {
    /// The engine plans nothing, so the launcher does: LLAMA_GUPPI=0 is set on the computer, or the running server
    /// said it has no plan of its own.
    pub guppi_off: bool,
    /// The last prompts' sizes in tokens (Reading speed Auto, the Conductor's load step).
    pub recent_prompts: Vec<f64>,
    /// Brains loaded without --cache-reuse after an "Invalid input batch".
    pub no_reuse: BTreeSet<String>,
    /// Brains whose picture reader is let go for room.
    pub eyes_shut: BTreeSet<String>,
    /// Brains that get their family's chat template even though their file has one (reliability 228).
    pub forced_templates: Vec<String>,
    /// A step that left the card short before, per brain.
    pub cond_cap: BTreeMap<String, u64>,
    pub profile: Option<Profile>,
    /// Room (MiB) the engine's fit leaves free on the card, per brain, after a load spilled past the card into shared
    /// memory (server.rs spill check; Bob's GUPPI calibrate does the same with fitTargetMiB). Kept in the data folder.
    pub fit_room: BTreeMap<String, u64>,
    pub speeds: Option<Speeds>,
    /// The second server's threads (llamacpp.js besideThreads), set only on the engine beside the main one. It takes
    /// the place of every other thread choice, as Node's role check comes first.
    pub beside_threads: Option<usize>,
    /// Built-in graphics: what each brain may use after running out of memory before (engine-care.json apuFit).
    pub apu_fit: BTreeMap<String, super::apu_fit::Rec>,
    /// The smaller reading steps brains needed before (step_fit.rs; Node's careData.stepFit).
    pub step_fit: BTreeMap<String, Value>,
    /// Other Mesh devices' cards this load is split over (mesh_card.rs), for this load only.
    pub lent: Option<Lent>,
}

/// The lent cards of one load.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lent {
    /// host:port of each card's gate, in the order the engine gets them.
    pub at: Vec<String>,
    /// How much the engine leaves free on each, in MiB, when a device said (built-in graphics); else 0.
    pub margins: Vec<u64>,
    /// Live link monitor: the engine files the link's lines one level below what it shows.
    pub live: bool,
}

/// llamacpp.js SPREAD_FIT_TARGET_MIB and SPREAD_UBATCH: a split load keeps more room free on each card and reads in
/// smaller steps, since a lent card first refused the engine's working buffers.
const LENT_FREE_MIB: u64 = 2048;
const LENT_STEP: &str = "512";

/// The command line of a load split over lent cards (startEngineNow's spread and spreadArgs).
fn lent_args(cfg: &Value, args: &mut Vec<String>, l: &Lent) -> Option<String> {
    let mut note = None;
    // A split set by hand is for this computer's cards; with lent ones --fit sizes each card's share.
    if lc(cfg)["fit"] != Value::Bool(false) && has_any(args, &["-ts", "--tensor-split"]) {
        while remove_pair(args, "-ts") || remove_pair(args, "--tensor-split") {}
        while remove_pair(args, "--fit") {}
        args.extend(sv(&["--fit", "on"]));
        note = Some("the split set by hand (-ts) was left out for this load; each card's share is sized to fit instead".to_string());
    }
    if int(&lc(cfg)["batch"]).is_none() && int(&lc(cfg)["ubatch"]).is_none() {
        while remove_pair(args, "-b") || remove_pair(args, "-ub") {}
    }
    args.extend(["--rpc".into(), l.at.join(",")]);
    if has(args, "--fit") && !has_any(args, &["--fit-target", "-fitt"]) {
        let own = LENT_FREE_MIB.to_string();
        let target = if l.margins.iter().any(|m| *m > 0) { l.margins.iter().map(|m| (*m).max(LENT_FREE_MIB).to_string()).chain([own]).collect::<Vec<_>>().join(",") } else { own };
        args.extend(["--fit-target".into(), target]);
    }
    if !has_any(args, &["-ub", "--ubatch-size"]) {
        args.extend(sv(&["-ub", LENT_STEP]));
    }
    if l.live && !has(args, "-lv") {
        args.extend(sv(&["-lv", "4"]));
    }
    note
}

/// The Conductor's plan for this load.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cond {
    pub chat: u64,
    pub max: u64,
    pub load: u64,
    pub cache_base: u64,
    pub win_full: u64,
    pub spare_mib: u64,
    /// Built-in graphics (condApu): the chat step to start, at most APU_MAX_STEP, no fill, no switching by speed.
    pub apu: bool,
}

#[derive(Debug, Clone)]
pub struct Built {
    pub args: Vec<String>,
    /// Engine tuning's keys and the ones Bob adds for this load (Node's tuneEnv).
    pub tune_env: Env,
    pub cond: Cond,
    pub gguf: PathBuf,
    /// Hot experts' ranking for the engine (Node's hotEnv), passed only while the cache is on the command line.
    pub hot_env: Env,
    /// The logbook lines this load's choices call for (Node's this.log('engine', ...) while it builds).
    pub notes: Vec<String>,
    /// Whether GUPPI may fit the reading step after this load (step_fit.rs; Node's stepFitCan without the step set
    /// by hand).
    pub step_fit_can: bool,
    /// The engine plans every setting nobody picked by hand (`engine_plans_all`).
    pub engine_plans: bool,
    /// The chat size passed for this load. None: the engine picks it, or a flag typed by hand sets it.
    pub size: Option<u64>,
}

/// A brain's files (resolve).
#[derive(Debug, Clone, PartialEq)]
pub struct Files {
    pub gguf: PathBuf,
    pub mmproj: Option<PathBuf>,
    pub args: Option<Vec<String>>,
}

fn lc(cfg: &Value) -> &Value {
    &cfg["llamacpp"]
}

/// A model file you added (own_models.rs), from its own entry in the list.
fn own_files(cfg: &Value, model: &str) -> Option<Files> {
    let own = crate::config::clean_own_models(cfg.get("ownModels")).into_iter().find(|o| o["id"] == *model)?;
    let file = |k: &str| own[k].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    Some(Files { gguf: file("gguf")?, mmproj: file("mmproj"), args: None })
}

/// The name a person knows the model by: the one in your list of added models, else the id itself.
pub fn shown_name(cfg: &Value, model: &str) -> String {
    crate::config::clean_own_models(cfg.get("ownModels")).into_iter().find(|o| o["id"] == *model).and_then(|o| o["name"].as_str().map(str::to_string)).filter(|n| !n.is_empty()).unwrap_or_else(|| model.to_string())
}

/// Ollama name, a brain set in llamacpp.models, or a model file you added -> its files. Lightsmith's own: Node reads
/// llamacpp.models only, which has no entry for an added model picked any other way than Make default.
pub fn resolve(cfg: &Value, model: &str) -> Result<Files, String> {
    let o = at(lc(cfg), &["models", model]);
    match o {
        Value::Object(m) => {
            return Ok(Files {
                gguf: PathBuf::from(m.get("gguf").map(js_str).unwrap_or_default()),
                mmproj: m.get("mmproj").filter(|v| truthy(v)).map(|v| PathBuf::from(js_str(v))),
                args: m.get("args").and_then(strings),
            })
        }
        v if truthy(v) => return Ok(Files { gguf: PathBuf::from(js_str(v)), mmproj: None, args: None }),
        _ => {}
    }
    if let Some(own) = own_files(cfg, model) {
        return Ok(own);
    }
    if model.starts_with("own-") {
        return Err(format!("I can't find the model files for {model}: it's no longer on your list of added models. Choose another model under Models, or add its file again."));
    }
    // Bob's catalogue (catalog.json, Get models) is looked at first in Node; not ported, so only Ollama's folder here.
    let dir = lc(cfg)["ollamaModelsDir"].as_str().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(cfg["agentDir"].as_str().unwrap_or("")).join("models"));
    let (name, tag) = model.split_once(':').unwrap_or((model, "latest"));
    let tag = tag.split(':').next().unwrap_or("latest");
    let parts: Vec<&str> = if name.contains('/') { name.split('/').collect() } else { vec!["library", name] };
    let mut manifest = dir.join("manifests").join("registry.ollama.ai");
    for p in parts {
        manifest = manifest.join(p);
    }
    manifest = manifest.join(tag);
    let m = super::super::home::read_json(&manifest).ok_or_else(|| format!("I can't find the model files for {model} (looked in {}).", manifest.display()))?;
    let blob = |ty: &str| {
        m["layers"].as_array().and_then(|l| l.iter().find(|x| x["mediaType"] == format!("application/vnd.ollama.image.{ty}"))).map(|l| dir.join("blobs").join(js_str(&l["digest"]).replacen(':', "-", 1)))
    };
    let gguf = blob("model").ok_or_else(|| format!("{model} has no model file in its manifest."))?;
    Ok(Files { gguf, mmproj: blob("projector"), args: None })
}

/// The llama-server Bob starts: the one set by hand, or the one in his engine folder.
pub fn exe_path(cfg: &Value, platform: &str) -> PathBuf {
    match lc(cfg)["exe"].as_str().filter(|s| !s.is_empty()) {
        Some(e) => PathBuf::from(e),
        None => PathBuf::from(cfg["agentDir"].as_str().unwrap_or("")).join("llama.cpp").join(if platform == "win32" { "llama-server.exe" } else { "llama-server" }),
    }
}

fn read_marker(f: &Path, bom: bool) -> Option<Value> {
    let t = std::fs::read_to_string(f).ok()?;
    let t = if bom { t.strip_prefix('\u{feff}').unwrap_or(&t).to_string() } else { t };
    serde_json::from_str(&t).ok()
}
fn b_number(v: &Value) -> u64 {
    let s = js_str(v);
    let n = x_num(s.strip_prefix('b').unwrap_or(&s));
    if n.is_finite() && n > 0.0 {
        n as u64
    } else {
        0
    }
}
fn x_num(s: &str) -> f64 {
    super::js::str_num(s)
}
/// The llama.cpp build number from the marker beside the engine, then the one in Bob's engine folder (0: unknown).
pub fn build_no(cfg: &Value, exe: &Path) -> u64 {
    let own = PathBuf::from(cfg["agentDir"].as_str().unwrap_or("")).join("llama.cpp");
    for dir in [exe.parent().map(Path::to_path_buf).unwrap_or_default(), own] {
        if let Some(n) = read_marker(&dir.join("bob-llamacpp.json"), false).map(|m| b_number(&m["version"])).filter(|n| *n > 0) {
            return n;
        }
        if let Some(n) = read_marker(&dir.join("bob-brainengine.json"), true).map(|m| b_number(&m["base"])).filter(|n| *n > 0) {
            return n;
        }
    }
    0
}
/// public/engine-name.js brainEngineBuild(tag).n: Lamplight's own build number from its release name (0: not Lamplight).
pub fn be_number(tag: &str) -> u64 {
    let t = tag.trim();
    // Lamplight's release names: "lamplight-<n>b<base>" since 48, "brain-engine-<n>b<base>" before.
    let Some(rest) = t.strip_prefix("lamplight-").or_else(|| t.strip_prefix("brain-engine-")) else { return 0 };
    if let Some(v) = rest.strip_prefix('v') {
        return if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) { v.parse().unwrap_or(0) } else { 0 };
    }
    if let Some((a, b)) = rest.split_once('b') {
        if !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()) && !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()) {
            return a.parse().unwrap_or(0);
        }
    }
    0
}
/// Lamplight's build number from the marker next to the engine (beNo).
pub fn be_no(exe: &Path) -> u64 {
    let Some(dir) = exe.parent() else { return 0 };
    read_marker(&dir.join("bob-brainengine.json"), true).map(|m| be_number(&js_str(&m["version"]))).unwrap_or(0)
}
/// The llama.cpp build number in an engine's --version text ("version: 12617 (a60927d)"); 0 when there is none.
/// Lightsmith's own (Dec 14): with no number, every build-gated flag (--fit, --load-mode, the prompt cache) stayed
/// off and a model bigger than the card was started whole and crashed.
pub fn version_build(text: Option<&str>) -> u64 {
    let Some(t) = text else { return 0 };
    let num = |from: &str| -> u64 { from.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0) };
    // Lamplight prints "version: 1.0.0-dev (build 12708, commit ...)"; llama.cpp prints "version: 12708 (...)".
    if let Some(at) = t.find("(build ") {
        return num(&t[at + 7..]);
    }
    let Some(at) = t.find("version:") else { return 0 };
    let n = num(&t[at + 8..]);
    if t[at + 8..].trim_start().chars().skip_while(|c| c.is_ascii_digit()).next() == Some('.') { 0 } else { n }
}
/// The flag that loads a brain without memory-mapping: by build number, else from the engine's own --help.
pub fn load_flag(build: u64, help: Option<&str>) -> Option<&'static str> {
    if build > 0 {
        return Some(if build >= 12032 { "load-mode" } else { "no-mmap" });
    }
    let h = help?;
    let word = |w: &str| h.match_indices(w).any(|(i, m)| h[i + m.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_')));
    if word("--load-mode") {
        Some("load-mode")
    } else if word("--no-mmap") {
        Some("no-mmap")
    } else {
        None
    }
}

fn help_has_kv(text: &str, ty: &str) -> bool {
    let Some(at) = text.find("--cache-type-v") else { return false };
    let t = &text[at..];
    let Some(s) = t.find("allowed values:") else { return false };
    let mut lines = t[s..].split('\n');
    let mut block = lines.next().unwrap_or("").to_string();
    for l in lines {
        let l2 = l.strip_prefix('\r').unwrap_or(l);
        let _ = l2;
        // (?:\r?\n[ \t]+[^-\s][^\n]*): the \r belongs to the line before, so a following line starts right after \n.
        let rest = l.trim_start_matches([' ', '\t']);
        if rest.len() < l.len() && rest.chars().next().is_some_and(|c| c != '-' && !c.is_whitespace()) {
            block.push('\n');
            block.push_str(l);
        } else {
            break;
        }
    }
    block.match_indices(ty).any(|(i, m)| {
        let pre = block[..i].chars().last();
        let post = block[i + m.len()..].chars().next();
        let w = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        !w(pre) && !w(post)
    })
}
fn word_in(text: &str, w: &str) -> bool {
    text.match_indices(w).any(|(i, m)| {
        let ok = |c: Option<char>| c.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
        ok(text[..i].chars().last()) && ok(text[i + m.len()..].chars().next())
    })
}
/// GUPPI's spare room on the card for Vulkan builds (MiB), until Lamplight 52 sets it itself.
pub const VULKAN_MARGIN_KEY: &str = "LLAMA_GUPPI_MARGIN_MIB";
pub const VULKAN_MARGIN_MIB: &str = "2048";
/// Lamplight 55 can write broken text with Gemma 4 on CUDA while GUPPI is on (Lamplight's report, Dec 24); 0 here
/// avoided it on their three prompts up to 6K tokens, tool jobs untested. This, `gemma4_fault` and the line in
/// data/rentjob/chat-pod.sh can go once nobody runs 55.
pub const GEMMA4_KEY: &str = "LLAMA_KQ_MASK_POS";
/// Whether this start is the one that fault touches: Gemma 4 on a CUDA build of Lamplight 55. Release 56 has
/// the fix, so it switches off there by itself.
pub fn gemma4_fault(info: Option<&gguf::Info>, be: u64, exe: &Path) -> bool {
    be == 55 && info.is_some_and(|i| i.arch.to_lowercase().starts_with("gemma4")) && cuda_build(exe)
}
/// Whether the engine beside `exe` has CUDA's library.
fn cuda_build(exe: &Path) -> bool {
    let dir = exe.parent().unwrap_or(Path::new("."));
    std::fs::read_dir(dir).is_ok_and(|r| r.filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().to_lowercase().contains("ggml-cuda")))
}
/// Whether the engine beside `exe` is a Vulkan build (Vulkan's library there and no CUDA one).
pub fn vulkan_build(exe: &Path) -> bool {
    let dir = exe.parent().unwrap_or(Path::new("."));
    let files: Vec<String> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_lowercase()).collect()).unwrap_or_default();
    let any = |p: &str| files.iter().any(|f| f.contains(p));
    any("ggml-vulkan") && !any("ggml-cuda")
}
/// kvCaps: what the engine's --help offers for the chat memory, checked against what its card files can run.
pub fn kv_caps(exe: &Path, help: Option<&str>, platform: &str) -> Caps {
    let named = exe.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("llama-server"));
    let (Some(text), true) = (help, named && exe.exists()) else { return Caps::default() };
    let dir = exe.parent().unwrap_or(Path::new("."));
    let files: Vec<String> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_lowercase()).collect()).unwrap_or_default();
    let vk = read_marker(&dir.join("lamplight-vulkan.json"), true).filter(Value::is_object);
    let vk_kv = |t: &str| vk.as_ref().and_then(|v| v["kv"].as_array()).is_some_and(|a| a.iter().any(|x| x == t));
    let any = |p: &str| files.iter().any(|f| f.contains(p));
    let vulkan_only = any("ggml-vulkan") && !any("ggml-cuda");
    let card_ok = platform != "darwin" && (any("ggml-cuda") || (!any("ggml-metal") && (!vulkan_only || vk_kv("q3_0"))));
    if !card_ok {
        return Caps::default();
    }
    let (vq2, lse) = if vulkan_only { (vk_kv("q2_kv"), vk.as_ref().is_some_and(|v| v["lse"] == Value::Bool(true))) } else { (true, true) };
    let q3 = help_has_kv(text, "q3_0");
    Caps { q3, tiers: q3 && word_in(text, "LLAMA_KV_TIERS") && lse, q2: q3 && help_has_kv(text, "q2_kv") && vq2, sink: word_in(text, "LLAMA_KV_SINK") && lse }
}

/// What a model file holds in memory: every part of a split one, without its lookup table.
fn file_size(p: &Path) -> f64 {
    parts::held_bytes(p).unwrap_or(0) as f64
}
fn bigger_than_memory(cfg: &Value, f: &Facts, gguf_file: &Path) -> bool {
    let Some(size) = parts::held_bytes(gguf_file).map(|n| n as f64) else { return false };
    let ram = f.total_ram - 6e9;
    let card = x::card_gb(cfg) * 1e9 * 0.8;
    ram > 0.0 && size > ram + card
}
/// Whether the engine is left to pick every setting that nobody set by hand (extras::PLANS_ALL_FROM_BE). Not on the
/// processor, over lent cards, for the second server or on built-in graphics: the launcher still plans those.
fn engine_plans_all(cfg: &Value, be: u64, cpu: bool, mem: &Memory) -> bool {
    be >= x::PLANS_ALL_FROM_BE && !mem.guppi_off && !cpu && mem.lent.is_none() && mem.beside_threads.is_none() && !is_true(&cfg["sharedGraphics"])
}

/// Whether the chat size for this load was picked by a person: a Size for the session, one for the model, a `ctx` in the
/// config file other than the one a new file starts with, or room for several questions at once (self-improvement).
pub fn size_picked(cfg: &Value, model: &str) -> bool {
    let session = &crate::status::current_session(cfg)["id"];
    let chosen = |v: &Value| v.as_i64().is_some_and(|n| crate::status::CTX_CHOICES.contains(&n));
    let pre = strings(&lc(cfg)["preArgs"]).unwrap_or_default();
    session.as_str().is_some_and(|id| chosen(&cfg["sessionCtx"][id]))
        || crate::agent::flow::picked_ctx(cfg, model).is_some()
        || pos_int(&lc(cfg)["ctx"]).is_some_and(|c| c as u64 != DEFAULT_CTX)
        || has_any(&pre, &["-np", "--parallel"])
}

/// `llamacpp.args` without the flags a new config file starts with (home_find.rs), which nobody picked.
fn without_starting(hand: &[String]) -> Vec<String> {
    const STARTING: [&str; 6] = ["-fa", "on", "-ctk", "q8_0", "-ctv", "q8_0"];
    hand.strip_prefix(&STARTING.map(String::from)).unwrap_or(hand).to_vec()
}

fn ctx_value(ctx: Option<u64>, cfg: &Value) -> Value {
    match ctx.filter(|c| *c > 0) {
        Some(c) => Value::from(c),
        None => match &lc(cfg)["ctx"] {
            v if truthy(v) => v.clone(),
            _ => Value::from(DEFAULT_CTX),
        },
    }
}
fn remove_pair(args: &mut Vec<String>, flag: &str) -> bool {
    match args.iter().position(|a| a == flag) {
        Some(i) => {
            args.drain(i..(i + 2).min(args.len()));
            true
        }
        None => false,
    }
}

/// The longest piece an embedding server takes, in tokens: a library piece (1,800 characters) of dense symbols is about
/// 1,300. A model that reads less than this sets its own limit.
const VECTOR_PIECE: u64 = 2048;

/// Turns a chat brain's command line into an embedding server's. llama-server reads a piece in one physical batch and
/// answers 500 when it doesn't fit, except for models that pool the last token (Qwen3-Embedding), which it splits. So
/// the batch holds the longest piece, and 16 texts share one chat memory of four such pieces. Measured on 4 cores with
/// llama.cpp b12418: 32 short pieces took 6 s (one slot and the chat's 32k memory: 11 s) at 1.8 GB instead of 4.5 GB
/// with Qwen3-Embedding-0.6B, and 1.4 s instead of 3 s with nomic-embed-text-v1.5.
pub fn for_vectors(args: &mut Vec<String>, gguf: &Path, f: &Facts) {
    for flag in ["-c", "--ctx-size", "-b", "--batch-size", "-ub", "--ubatch-size", "-np", "--parallel", "--cache-reuse", "--cache-ram", "-cram", "--slot-save-path", "--pooling"] {
        while remove_pair(args, flag) {}
    }
    let info = gguf::info(gguf);
    let piece = info.as_ref().and_then(|i| i.ctx_train).filter(|c| *c > 0).unwrap_or(VECTOR_PIECE).min(VECTOR_PIECE);
    // Texts share one memory where the engine can; without that, each slot needs a whole piece of its own.
    let shares = f.help.as_deref().is_none_or(|h| h.contains("--kv-unified"));
    // A big model on a full computer: fewer texts at once in a quarter of the memory.
    let tight = f.free_ram.min(f.container_free) < file_size(gguf) * 1.2 + 3.0 * 1024f64.powi(3);
    let (slots, ctx) = match (shares, tight) {
        (true, false) => (16, piece * 4),
        (true, true) => (4, piece),
        (false, false) => (4, piece * 4),
        (false, true) => (1, piece),
    };
    for (flag, n) in [("-c", ctx), ("-b", piece), ("-ub", piece), ("-np", slots)] {
        args.extend([flag.to_string(), n.to_string()]);
    }
    if shares && !has_any(args, &["-kvu", "--kv-unified"]) {
        args.push("--kv-unified".into());
    }
    if !has(args, "--embedding") {
        args.push("--embedding".into());
    }
    // The file says how its vectors are made. One that doesn't would give a vector per word, which no search can use.
    if let Some(i) = info.filter(|i| i.pooling.is_none()) {
        let how = if i.arch.starts_with("qwen") { "last" } else { "mean" };
        args.extend(["--pooling".into(), how.into()]);
    }
}

/// Everything llama-server is started with (buildArgs), for the main engine. `card` is the Gaming card plan
/// ('none', 'borrow', 'whole') when the brain runs on the processor in the Gaming session.
#[allow(clippy::too_many_arguments)]
pub fn build_args(cfg: &Value, model: &str, ctx: Option<u64>, cpu: bool, card: Option<&str>, port: u16, exe: &Path, f: &Facts, mem: &Memory) -> Result<Built, String> {
    if let Some(l) = mem.lent.as_ref().filter(|l| !l.at.is_empty()) {
        // The room a model needed on this computer's card alone says nothing about a load split over several.
        let mem = Memory { fit_room: BTreeMap::new(), ..mem.clone() };
        let mut b = build_inner(cfg, model, ctx, cpu, card, port, exe, f, &mem)?;
        b.notes.extend(lent_args(cfg, &mut b.args, l).map(|n| format!("{model}: {n}")));
        b.step_fit_can = false;
        return Ok(b);
    }
    let mut b = build_inner(cfg, model, ctx, cpu, card, port, exe, f, mem)?;
    // startEngineNow (Nov 12, apu-fit.js): on built-in graphics, the brain goes where it really fits, read with the
    // memory free now.
    if !cpu && card != Some("none") {
        let c = num(Some(&ctx_value(ctx, cfg)));
        apu_place(cfg, model, &mut b.args, if c.is_finite() && c > 0.0 { c as u64 } else { DEFAULT_CTX }, exe, f, mem);
    }
    Ok(b)
}

/// Where a split model goes when the engine can't plan it: wholly on the card when it fits, else a mixture of experts
/// keeps its experts in RAM (read from the drive as needed when there are more of them than RAM) with a small cache of
/// them on the card, and any other model puts as many layers on the card as fit. The flags for the experts are the
/// ones Lamplight and Models ran DeepSeek V4.1 Flash IQ1_M with on Lamplight 55, with the 1.9 GB of spare room they
/// advise after that run ran out of card memory on a long prompt.
#[allow(clippy::too_many_arguments)]
fn place_split(cfg: &Value, args: &mut Vec<String>, env: &mut Env, gguf_file: &Path, info: Option<&gguf::Info>, ctx: u64, cpu: bool, step_by_hand: bool, f: &Facts, exe: &Path) {
    args.extend(sv(&["--fit", "off"]));
    if !has(args, "--no-repack") && !has(args, "--repack") {
        args.push("--no-repack".into());
    }
    if cpu || has(args, "-ngl") {
        return;
    }
    let card = x::card_gb(cfg) * 1024f64.powi(3);
    let shape = info.and_then(|i| i.shape.as_ref());
    let kv = crate::place::kv_bytes(shape.map(|s| s.per_token), ctx as f64, args, "", 4096.0).unwrap_or(0.0);
    let (size, room) = (file_size(gguf_file), card * 0.95 - kv - crate::place::WORK_BYTES);
    if size <= room {
        args.extend(sv(&["-ngl", "999"]));
    } else if info.is_some_and(|i| i.experts > 0) {
        args.extend(sv(&["-ngl", "999", "--cpu-moe"]));
        if card > 0.0 && cuda_build(exe) && !has(args, "--moe-cache-mib") {
            args.extend(sv(&["--moe-cache-mib", "1024", "--moe-cache-cpu-share", "1"]));
            for (k, v) in [("LLAMA_MOE_CACHE_LEARN", "8"), ("LLAMA_MOE_CACHE_FILL", "1"), ("LLAMA_MOE_CACHE_FILL_SPARE_MIB", "1936")] {
                env.entry(k.into()).or_insert_with(|| v.into());
            }
            // More experts than memory: read from the file as the system sees fit, they fill it to the last MB. The
            // engine reads the missed ones from the drive itself instead, keeps the busiest in a cache of a quarter of
            // the RAM and leaves 3 GB free (Lamplight's values for release 56, 16 GB of card and 32 GB of RAM).
            if bigger_than_memory(cfg, f, gguf_file) {
                let cache = (f.total_ram / 4.0 / 1048576.0).floor().to_string();
                for (k, v) in [("LLAMA_LOAD_STREAM", "1"), ("LLAMA_MOE_DRIVE", "1"), ("LLAMA_MOE_RAM_CACHE_MIB", cache.as_str()), ("LLAMA_MOE_RAM_CACHE_FREE_MIB", "3072"), ("LLAMA_MOE_PINNED_UPLOAD", "1")] {
                    env.entry(k.into()).or_insert_with(|| v.into());
                }
            }
        }
        // Each reading step goes through all the experts once, so a large step matters most when they are on the drive.
        if !step_by_hand {
            for fl in ["-b", "-ub"] {
                while remove_pair(args, fl) {}
            }
            args.extend(sv(&["-b", "2048", "-ub", "2048"]));
        }
    } else {
        let layers = shape.map_or(0, |s| s.layers) as f64;
        args.extend(["-ngl".into(), ((layers * (room.max(0.0) / size)).floor() as u64).to_string()]);
    }
}

/// llamacpp.js handPlaced: a placement set by hand (layers, experts, the Brains page, flags in the config file) is
/// never changed.
pub fn hand_placed(cfg: &Value, model: &str) -> bool {
    let lc = lc(cfg);
    let files = resolve(cfg, model).ok();
    let model_args = files.as_ref().and_then(|f| f.args.clone()).or_else(|| strings(&lc["modelArgs"][model])).unwrap_or_default();
    let mut hand = strings(&lc["preArgs"]).unwrap_or_default();
    hand.extend(strings(&lc["args"]).unwrap_or_default());
    hand.extend(model_args);
    if int(&lc["gpuLayers"]).is_some() || int(&lc["nCpuMoe"][model]).is_some() || lc["fit"] == Value::Bool(false) {
        return true;
    }
    let layers = files.as_ref().and_then(|f| gguf::info(&f.gguf)).and_then(|i| i.shape).map(|s| s.layers).unwrap_or(0);
    if !x::place_args(cfg, model, false, layers).is_empty() {
        return true;
    }
    has_any(&hand, &["-ngl", "--n-gpu-layers", "--gpu-layers", "--fit", "-ot", "--override-tensor", "--n-cpu-moe", "-ncmoe", "--cpu-moe", "-dev", "--device", "-ts", "--tensor-split"])
}

/// llamacpp.js handLoadMode: a load mode set by hand.
fn hand_load_mode(cfg: &Value, model: &str) -> bool {
    let lc = lc(cfg);
    let model_args = resolve(cfg, model).ok().and_then(|f| f.args).or_else(|| strings(&lc["modelArgs"][model])).unwrap_or_default();
    let mut hand = strings(&lc["preArgs"]).unwrap_or_default();
    hand.extend(strings(&lc["args"]).unwrap_or_default());
    hand.extend(model_args);
    has_any(&hand, &["--load-mode", "-lm", "--mmap", "--no-mmap"])
}

/// llamacpp.js apuNeed: what this brain needs at a chat memory size (the picture reader counted when it loads).
pub fn apu_need(cfg: &Value, model: &str, ctx: u64, f: &Facts, mem: &Memory) -> Option<super::apu_fit::Need> {
    let lc = lc(cfg);
    let files = resolve(cfg, model).ok()?;
    let size = parts::held_bytes(&files.gguf)? as f64;
    let no_eyes = strings(&lc["noEyes"]).unwrap_or_default();
    let extra = match &files.mmproj {
        Some(mm) if lc["vision"] != Value::Bool(false) && !no_eyes.iter().any(|m| m == model) && !mem.eye_shut(model) => file_size(mm),
        _ => 0.0,
    };
    let shape = gguf::info(&files.gguf).and_then(|i| i.shape);
    let c = if ctx > 0 { ctx } else { DEFAULT_CTX };
    let hand = strings(&lc["args"]);
    let margs = x::mem_args(cfg, model, hand.as_deref(), f.caps);
    let hand_v = hand.clone().unwrap_or_default();
    let t = x::tiers_env(cfg, model, c as f64, f.caps, &hand_v).get("LLAMA_KV_TIERS").cloned().unwrap_or_default();
    let sk = x::sink_env(cfg, model, c as f64, f.caps, &hand_v).get("LLAMA_KV_SINK").map(|s| format!("sink:{s}")).unwrap_or_default();
    let tiers = [t, sk].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(",");
    let kv = crate::place::kv_bytes(shape.as_ref().map(|s| s.per_token), c as f64, &margs, &tiers, 4096.0).unwrap_or((c.min(131072) * 60 * 1024) as f64);
    let ub = pos_int(&lc["ubatch"]).map(|u| u as f64).unwrap_or(512.0);
    // Built-in graphics count every brain as dense (the whole file), as the Legion Go's safe range was found with.
    super::apu_fit::need(size, kv, ub, extra, 0)
}

/// llamacpp.js apuFit: on built-in graphics, wholly on the graphics when it fits with room to spare, else as many
/// layers as fit, else the processor alone. Changes args. A placement set by hand is left alone.
fn apu_place(cfg: &Value, model: &str, args: &mut Vec<String>, ctx: u64, exe: &Path, f: &Facts, mem: &Memory) {
    use super::apu_fit::{self as apu, Place};
    if !is_true(&cfg["sharedGraphics"]) || mem.beside_threads.is_some() || hand_placed(cfg, model) {
        return;
    }
    let Some(need) = apu_need(cfg, model, ctx, f, mem) else { return };
    let layers = resolve(cfg, model).ok().and_then(|fs| gguf::info(&fs.gguf)).and_then(|i| i.shape).map(|s| s.layers).unwrap_or(0);
    let share = mem.apu_fit.get(model).map(|r| r.share).filter(|s| s.is_finite()).unwrap_or(1.0);
    // Math.max(0, ((Number(cfg.reservedGraphicsGB) || 0) - 0.5) * GB)
    let r = num(Some(&cfg["reservedGraphicsGB"]));
    let carve = (((if r.is_nan() { 0.0 } else { r }) - 0.5) * 1024f64.powi(3)).max(0.0);
    let (plan, _) = apu::place(&need, layers, f.free_ram, apu::keep_bytes(cfg), carve, x::card_gb(cfg) * 1024f64.powi(3), share);
    let drop = |args: &mut Vec<String>, flag: &str, value: bool| {
        let mut i = args.len();
        while i > 0 {
            i -= 1;
            if args[i] == flag {
                args.drain(i..(i + if value { 2 } else { 1 }).min(args.len()));
            }
        }
    };
    for fl in ["-ngl", "--n-gpu-layers", "--fit", "--fit-target", "-fitt", "-dev", "--device"] {
        drop(args, fl, true);
    }
    if plan == Place::Card {
        args.extend(sv(&["-ngl", "999"]));
        return;
    }
    let n = if let Place::Split(n) = plan { n } else { 0 };
    args.extend(["-ngl".into(), n.to_string()]);
    let build = match build_no(cfg, exe) {
        0 => version_build(f.version.as_deref()),
        b => b,
    };
    if plan == Place::Cpu && build >= 5000 {
        args.extend(sv(&["--device", "none"])); // nothing on the graphics at all
    }
    // Nov 23 (Legion Go): the processor's part stays memory-mapped (--load-mode mmap), so Windows can let go of it.
    // A load mode set by hand is kept.
    if !hand_load_mode(cfg, model) {
        drop(args, "--load-mode", true);
        drop(args, "--no-mmap", false);
        drop(args, "--mmap", false);
        if load_flag(build, f.help.as_deref()) == Some("load-mode") {
            args.extend(sv(&["--load-mode", "mmap"]));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_inner(cfg: &Value, model: &str, ctx: Option<u64>, cpu: bool, card: Option<&str>, port: u16, exe: &Path, f: &Facts, mem: &Memory) -> Result<Built, String> {
    let lc = lc(cfg);
    let files = resolve(cfg, model)?;
    let gguf_file = files.gguf.clone();
    if own_files(cfg, model).is_some() && !gguf_file.is_file() {
        return Err(format!("I can't find the model files for {}: {} isn't there. Put the file back, or choose another model under Models.", shown_name(cfg, model), gguf_file.display()));
    }
    let gs = gguf_file.to_string_lossy().into_owned();
    // Bob reads the build from a marker file beside the engine; an engine with none (a copied Lamplight) is asked.
    let build = match build_no(cfg, exe) { 0 => version_build(f.version.as_deref()), n => n };
    let be = be_no(exe);
    let n = |v: &Value, flag: &str| pos_int(v).map(|n| vec![flag.to_string(), n.to_string()]).unwrap_or_default();
    let model_args: Vec<String> = files.args.clone().or_else(|| strings(&lc["modelArgs"][model]).filter(|a| !a.is_empty())).unwrap_or_default();
    let plans_all = engine_plans_all(cfg, be, cpu, mem);
    let lc_args: Option<Vec<String>> = match strings(&lc["args"]) {
        a if plans_all => Some(without_starting(&a.unwrap_or_default())),
        a => a,
    };
    let mut hand = lc_args.clone().unwrap_or_default();
    hand.extend(model_args.iter().cloned());
    let tune = x::tuning_args(cfg, model, &hand, cpu);
    let mut env = tune.env.clone();
    let tuned_step = tune.taken.iter().any(|t| t == "-ub") || int(&lc["batch"]).is_some() || int(&lc["ubatch"]).is_some();
    let c = ctx_value(ctx, cfg);
    let c_num = num(Some(&c));
    let c_u = if c_num.is_finite() && c_num > 0.0 { c_num as u64 } else { 0 };
    let info = gguf::info(&gguf_file);
    if crate::model_safety::blocked_uploader(&gs) {
        return Err("this brain comes from an uploader known to ship harmful brains, so it won't be started".into());
    }
    if let Some(i) = &info {
        if let Some(why) = crate::model_safety::gguf_problem(&i.template, &i.tool_template, &i.origin, is_true(&cfg["allowRiskyTemplates"])) {
            return Err(format!("this brain won't be started: {why}"));
        }
    }

    let table_by_hand = has_any(&hand, &["--ple", "--shard"]);
    let table = if table_by_hand { parts::Table::NotNeeded } else { parts::table(&gguf_file) };
    // One missing part may be the one that held the table given apart: the engine says so if it isn't.
    let apart = table_by_hand || matches!(table, parts::Table::File(_));
    if let Some((_, why)) = parts::missing(&gguf_file).filter(|(gone, _)| *gone > 1 || !apart) {
        return Err(format!("{model} is not complete: {why}. All its parts have to be in one folder."));
    }
    if table == parts::Table::Missing {
        let of = info.as_ref().map(|i| i.basename.clone()).filter(|b| !b.is_empty()).unwrap_or_else(|| model.to_string());
        return Err(format!("{model} also needs its lookup table (the \"Engram\" file for {of}), which comes as a separate file. Put that file in the model's folder: {}", gguf_file.parent().unwrap_or(Path::new("")).display()));
    }
    if matches!(table, parts::Table::File(_)) && f.help.as_deref().is_some_and(|h| !h.contains("--ple")) {
        return Err(format!("{model} needs a newer engine: this one can't read the model's separate lookup table. Update Lamplight in Models, Programs."));
    }

    let mut args: Vec<String> = strings(&lc["preArgs"]).unwrap_or_default();
    args.extend(["-m".into(), gs.clone(), "--host".into(), "127.0.0.1".into(), "--port".into(), port.to_string()]);
    let sized = !plans_all || size_picked(cfg, model);
    if sized {
        args.extend(["-c".into(), js_str(&c)]);
    }
    if let parts::Table::File(t) = &table {
        // The engine reads the value as a comma-separated list.
        let t = t.to_string_lossy();
        args.extend(["--ple".into(), if t.contains(',') { format!("\"{t}\"") } else { t.into_owned() }]);
    }
    // layerArgs
    if cpu && card == Some("whole") {
        args.extend(sv(&["-ngl", "999"]));
    } else if cpu {
        args.extend(sv(&["-ngl", "0"]));
    } else if let Some(l) = int(&lc["gpuLayers"]) {
        args.extend(["-ngl".into(), l.to_string()]);
    }
    args.push("--jinja".into());
    // stretchArgs (Long memory)
    if (x::stretch_on(cfg) || x::self_work_on(cfg)) && !lc_args.as_ref().is_some_and(|a| has(a, "--rope-scaling")) {
        if let Some(i) = &info {
            if let (Some((native, most)), Some(train)) = (x::stretch_plan(i), i.ctx_train) {
                if c_num > train as f64 && c_num <= most as f64 {
                    args.extend(x::yarn_args(c_u, native));
                }
            }
        }
    }
    let no_eyes = strings(&lc["noEyes"]).unwrap_or_default();
    if let Some(mm) = &files.mmproj {
        if lc["vision"] != Value::Bool(false) && !no_eyes.iter().any(|m| m == model) && !mem.eye_shut(model) {
            args.extend(["--mmproj".into(), mm.to_string_lossy().into_owned()]);
        }
    }
    args.extend(x::mem_args(cfg, model, lc_args.as_deref(), f.caps));
    // threads
    if let Some(t) = mem.beside_threads {
        args.extend(["-t".into(), t.to_string()]);
    } else if let (true, Some((t, range))) = (cpu, x::cpu_plan(cfg, f.cpus, &f.cpu_model)) {
        args.extend(["-t".into(), t.to_string()]);
        if let Some(r) = range {
            args.extend(["--cpu-range".into(), r]);
        }
    } else if let Some(t) = x::laptop_threads(cfg, f.cpus, f.on_battery) {
        args.extend(["-t".into(), t.to_string()]);
    } else if pos_int(&lc["threads"]).is_some() {
        args.extend(n(&lc["threads"], "-t"));
    } else if let Some(t) = x::container_threads(cfg, f.cpus, f.container_limit) {
        args.extend(["-t".into(), t.to_string()]);
    }
    args.extend(n(&lc["batch"], "-b"));
    args.extend(n(&lc["ubatch"], "-ub"));
    let hand_batch = tune.taken.iter().any(|t| t == "-ub") || pos_int(&lc["batch"]).is_some() || pos_int(&lc["ubatch"]).is_some();
    // "Automatic" is the launcher's own pick by card size; a named speed is the person's.
    if !(plans_all && x::reading_is_auto(cfg, model)) {
        args.extend(x::reading_args(cfg, cpu, hand_batch, &mem.recent_prompts, model));
    }
    if cpu && is_true(&cfg["readyWhileTyping"]) {
        args.extend(["--slot-save-path".into(), x::start_dir(cfg).to_string_lossy().into_owned()]);
    } else if x::chat_places_on(cfg) {
        args.extend(["--slot-save-path".into(), x::places_dir(cfg).to_string_lossy().into_owned()]);
    }
    args.extend(model_args.iter().cloned());
    args.extend(tune.args.iter().cloned());
    match int(&lc["nCpuMoe"][model]) {
        Some(k) => args.extend(["--n-cpu-moe".into(), k.to_string()]),
        None => args.extend(x::place_args(cfg, model, cpu, info.as_ref().and_then(|i| i.shape.as_ref()).map(|s| s.layers).unwrap_or(0))),
    }
    // --fit, unless a placement is pinned by hand or fit is off
    let fit_on = match &lc["fit"] {
        Value::Bool(b) => *b,
        // An engine whose build is still unknown says itself whether it has --fit.
        _ => build >= 12000 || (build == 0 && f.help.as_deref().is_some_and(|h| h.contains("--fit "))),
    };
    let pinned = has_any(&args, &["--n-cpu-moe", "-ncmoe", "--cpu-moe", "-ot", "--override-tensor", "--fit"]);
    // Up to Lamplight 56 the engine's own plan reads part 1 only, which here holds next to nothing: it is switched off
    // and the model is placed by its real size.
    let placed = !pinned && (x::GUPPI_FROM_BE..=x::GUPPI_PART1_TO_BE).contains(&be) && mem.lent.is_none() && !is_true(&cfg["sharedGraphics"]) && parts::weights_past_first(&gguf_file);
    if placed {
        env.entry("LLAMA_GUPPI".into()).or_insert_with(|| "0".into());
        let by_hand = hand_batch || has_any(&hand, &["-b", "-ub", "--batch-size", "--ubatch-size"]);
        place_split(cfg, &mut args, &mut env, &gguf_file, info.as_ref(), c_u, cpu, by_hand, f, exe);
    } else if plans_all && !pinned && fit_on {
        // The engine places the model itself; `--fit on` would count as a placement by hand.
    } else if !pinned && !cpu && fit_on {
        args.extend(sv(&["--fit", "on"]));
    } else if !has(&args, "-ngl") {
        args.extend(sv(&["-ngl", "999"]));
    }
    // Lightsmith (Dec 17): a brain that spilled past the card before gets the room it was short, so the fit leaves it.
    if has(&args, "--fit") && !has_any(&args, &["--fit-target", "-fitt"]) {
        if let Some(room) = mem.fit_room.get(model).filter(|r| **r > 0) {
            args.extend(["--fit-target".into(), room.to_string()]);
        }
    }
    // Windows lends the card's memory out past what is free and spills the rest into shared memory (slow) instead of
    // failing, so the fit plans by Windows' own budget for the card (Lamplight patch 0068, GGML_CUDA_WDDM_BUDGET; an
    // engine without the patch ignores the key). A setting of 0 keeps it off. Unproven in our lab, as we have yet to
    // test it on npc.
    if f.platform == "win32" && has(&args, "--fit") && !env.contains_key("GGML_CUDA_WDDM_BUDGET") {
        env.insert("GGML_CUDA_WDDM_BUDGET".into(), "1".into());
    }
    // Lamplight 51 (Dec 17): on Vulkan the card's free-memory report runs low, so GUPPI keeps 2 GiB back when it fits
    // the brain to the card. Lamplight 52 (its PR 132) does this itself; until then the launcher sets the key. A value
    // already set wins.
    if be < 52 && vulkan_build(exe) && !env.contains_key(VULKAN_MARGIN_KEY) {
        env.insert(VULKAN_MARGIN_KEY.into(), VULKAN_MARGIN_MIB.into());
    }
    if !cpu && gemma4_fault(info.as_ref(), be, exe) && !env.contains_key(GEMMA4_KEY) {
        env.insert(GEMMA4_KEY.into(), "0".into());
    }
    let prof = mem.profile.clone();
    let step_flags = ["-b", "-ub", "--batch-size", "--ubatch-size"];
    let hand_step = has_any(&hand, &step_flags);
    // Nov 27 GUPPI fits his working memory to the card (step_fit.rs): the smaller reading step this brain needed
    // before. A step set by hand, or one GUPPI's Calibrate found for this brain (its profile's ubCap), wins.
    let mut notes: Vec<String> = Vec::new();
    let step_fit_can;
    {
        let by_hand = prof.as_ref().is_some_and(|p| p.ub_cap > 0.0) || tuned_step || hand_step;
        let can = x::step_fit_on(cfg) && !plans_all && !cpu && mem.beside_threads.is_none() && !by_hand && !is_true(&cfg["sharedGraphics"]);
        step_fit_can = can;
        let asked = num(Some(&ctx_value(ctx, cfg)));
        let sf = if can && asked > 0.0 { super::step_fit::step_for(&mem.step_fit, model, asked as u64, be, false) } else { None };
        match sf {
            Some(r) => {
                let ub = r["ub"].as_f64().unwrap_or(512.0) as u64;
                args = x::with_step(&args, ub);
                notes.push(format!("{model}: reading step {ub}, because at a bigger step this brain's working memory didn't fit the card (GUPPI fits his working memory to the card)"));
            }
            // The engine prints the buffer sizes only from -lv 4, so a brain whose step isn't known yet loads with it.
            None if can && !has_any(&args, &["-lv", "--verbosity", "--log-verbosity"]) => args.extend(sv(&["-lv", "4"])),
            None => {}
        }
    }
    // The Conductor
    let mut cond = Cond::default();
    let card_bytes = x::card_gb(cfg) * 1024f64.powi(3);
    if !plans_all && x::conductor_on(cfg) && (x::conductor_picked(cfg) || x::conductor_default_fits(be)) && !cpu && !tuned_step && !hand_step {
        if !has(&args, "--slot-save-path") {
            args.extend(["--slot-save-path".into(), x::data_dir(cfg).join("conductor").to_string_lossy().into_owned()]);
        }
        cond.chat = match args.iter().rposition(|a| a == "-ub") {
            Some(i) => {
                let v = num(args.get(i + 1).map(|s| Value::String(s.clone())).as_ref());
                if v.is_finite() && v != 0.0 {
                    v as u64
                } else {
                    x::CHAT_STEP
                }
            }
            None => 512,
        };
        if let Some(p) = &prof {
            if p.fit_target_mib > 0.0 && has(&args, "--fit") && !has_any(&args, &["--fit-target", "-fitt"]) {
                args.extend(["--fit-target".into(), js_num(p.fit_target_mib)]);
            }
            if p.ub_cap > 0.0 {
                for fl in ["-ub", "--ubatch-size", "-b", "--batch-size"] {
                    while remove_pair(&mut args, fl) {}
                }
                args.extend(["-b".into(), "512".into(), "-ub".into(), js_num(p.ub_cap)]);
                cond.chat = p.ub_cap as u64;
            }
            if let (Some(k), true, None) = (p.cpu_moe, has(&args, "--fit"), int(&lc["nCpuMoe"][model])) {
                for fl in ["--fit", "--fit-target", "-fitt", "-ngl", "--n-gpu-layers"] {
                    remove_pair(&mut args, fl);
                }
                args.extend(["--n-cpu-moe".into(), k.to_string(), "-ngl".into(), "999".into()]);
            }
            if p.wddm_budget && f.platform == "win32" && !env.contains_key("GGML_CUDA_WDDM_BUDGET") {
                env.insert("GGML_CUDA_WDDM_BUDGET".into(), "1".into());
            }
        }
        let keep_bob = prof.as_ref().is_some_and(|p| p.keep_bob);
        let apu = is_true(&cfg["sharedGraphics"]);
        if !has(&args, "--moe-cache-mib") && !keep_bob && !apu && be >= x::FILL_FROM_BE && x::cond_cache_wanted(info.as_ref().map(|i| i.experts).unwrap_or(0), file_size(&gguf_file), card_bytes) {
            args.extend(["--moe-cache-mib".into(), x::COND_CACHE_MIB.to_string()]);
        }
        cond.cache_base = args.iter().rposition(|a| a == "--moe-cache-mib").map(|i| num(args.get(i + 1).map(|s| Value::String(s.clone())).as_ref())).filter(|v| v.is_finite() && *v > 0.0).map(|v| v as u64).unwrap_or(0);
        cond.win_full = if x::conductor_on(cfg) && is_true(at(cfg, &["engineTuning", "fitWindow"])) && cond.cache_base > 0 { c_u } else { 0 };
        cond.max = x::read_step_for(c_u);
        // built-in graphics (the Go's safe range): read at most APU_MAX_STEP, no fill, no switching by speed
        cond.apu = apu;
        if apu {
            cond.max = cond.chat.max(cond.max.min(x::APU_MAX_STEP));
        }
        if let Some(cap) = mem.cond_cap.get(model).filter(|c| **c > 0) {
            cond.max = cond.chat.max(cond.max.min(*cap));
        }
        if let Some(p) = prof.as_ref().filter(|p| p.cap > 0.0) {
            cond.max = cond.chat.max(cond.max.min(p.cap as u64));
        }
        if keep_bob {
            cond.max = cond.chat;
        }
        let recent: Vec<f64> = mem.recent_prompts.iter().copied().filter(|v| *v > 0.0).collect();
        let read_tok = if recent.is_empty() { 16384.0 } else { recent.iter().sum::<f64>() / recent.len() as f64 };
        if !apu {
            cond.max = x::load_step_by_speed(mem.speeds.as_ref(), cond.chat, cond.max, read_tok);
        }
        let fill = if apu { Env::new() } else { x::fill_env(cond.cache_base, be, &env, cond.max) };
        // Nov 24, the Legion Go: on built-in graphics it loads at its read step only while that leaves Windows its
        // floor with the brain in, and only with a copy cache.
        let apu_room = apu && cond.cache_base > 0 && cond.max > cond.chat && super::apu_fit::step_ok(cond.chat, cond.max, f.free_ram - file_size(&gguf_file));
        let at_read = cond.max > cond.chat && if apu { apu_room } else { fill.contains_key("LLAMA_MOE_CACHE_FILL") };
        if at_read {
            args = x::load_at_step(&args, cond.max);
        }
        cond.load = if at_read { cond.max.max(cond.chat) } else { cond.chat };
        if fill.contains_key("LLAMA_MOE_CACHE_FILL") {
            cond.spare_mib = prof.as_ref().filter(|p| p.fill_spare_mib > 0.0).map(|p| p.fill_spare_mib as u64).unwrap_or(0);
            env.extend(fill);
        }
    }
    // 103 Lock brain memory
    // Dec 4 2026: never for a lookup-table brain (Qwen 4): locking would hold its whole table in RAM.
    if is_true(&cfg["lockBrainMemory"]) && !cpu && !x::has_lookup_table(info.as_ref()) {
        let size = file_size(&gguf_file);
        // Number(cfg.gpuVramGB || cfg.cardGB) || 0
        let card = super::js::num0(Some(if truthy(&cfg["gpuVramGB"]) { &cfg["gpuVramGB"] } else { &cfg["cardGB"] })) * 1024f64.powi(3) * 0.9;
        let room = x::lock_room(f.total_ram, f.free_ram, (size - card).max(0.0), &f.platform, f.arm);
        if plans_all && room && !has(&args, "--mlock") {
            args.push("--mlock".into());
        } else {
            let add = x::lock_memory_args(cfg, &args, cpu, room);
            args.extend(add);
        }
    }
    if build >= 4100 && !has(&args, "--no-webui") && !has(&args, "--webui") {
        args.push("--no-webui".into());
    }
    // Nov 16 Hot experts on the card: Lamplight's expert cache, filled at load from this brain's profile (hot.rs).
    // From Lamplight 57 the engine picks the cache's size and share itself; ours would send missed experts to the
    // processor past its drive cache and fill the RAM (Lamplight, Dec 26). LLAMA_GUPPI=0 set by hand brings it back.
    let plans = be > x::GUPPI_PART1_TO_BE && env.get("LLAMA_GUPPI").is_none_or(|v| v != "0");
    let hot = super::hot::hot_args(cfg, model, &args, cpu || mem.beside_threads.is_some() || plans, build, Some(&gguf_file));
    args.extend(hot.args.iter().cloned());
    notes.extend(super::hot::hot_line(model, &hot));
    let hot_env = hot.env;
    // The model's heal adapter, and its cold experts from the drive (picked in the Lab, Fit a big model). A lever set
    // by hand wins.
    if mem.beside_threads.is_none() {
        let (add, keys, said) = crate::lab_fit::launch(cfg, model, &args, !cpu && has(&args, "--moe-cache-mib") && !env.contains_key("LLAMA_MOE_DRIVE"));
        args.extend(add);
        for (k, v) in keys {
            env.entry(k.into()).or_insert_with(|| v.into());
        }
        notes.extend(said);
    }
    let partly = ["--fit", "--n-cpu-moe", "-ncmoe", "--cpu-moe", "-ot", "--override-tensor"];
    let split = plans_all || has_any(&args, &partly);
    // From 60 the engine decides how the file is read; `--no-repack` is still the launcher's.
    let reads_whole = !plans_all && !cpu && lc["loadMode"] != "mmap" && !x::has_lookup_table(info.as_ref()) && !has_any(&args, &["--mmap", "--no-mmap", "--load-mode", "-lm"]) && has_any(&args, &partly) && !bigger_than_memory(cfg, f, &gguf_file);
    if reads_whole {
        match load_flag(build, f.help.as_deref()) {
            Some("load-mode") => args.extend(sv(&["--load-mode", "none"])),
            Some(_) => args.push("--no-mmap".into()),
            None => {}
        }
    } else if !cpu && build >= 12032 && !has_any(&args, &["-nr", "--no-repack", "--repack"]) && split && bigger_than_memory(cfg, f, &gguf_file) {
        args.push("--no-repack".into());
    }
    if !has_any(&args, &["-np", "--parallel"]) {
        args.extend(sv(&["-np", "1"]));
    }
    if !plans_all && build >= 4500 && !has(&args, "--cache-reuse") && !mem.no_reuse.contains(model) {
        args.extend(["--cache-reuse".into(), CACHE_REUSE.to_string()]);
    }
    if !plans_all && build >= 7000 && !has_any(&args, &["--cache-ram", "-cram"]) {
        let file = file_size(&gguf_file);
        let floor = env.get("LLAMA_MOE_RAM_FLOOR_MIB").map(|v| x_num(v)).unwrap_or(f64::NAN);
        let shared = is_true(&cfg["sharedGraphics"]);
        let keep = if shared { super::apu_fit::keep_bytes(cfg) } else if floor.is_finite() && floor > 0.0 { floor * 1048576.0 } else { 512.0 * 1048576.0 };
        let brain_ram = if cpu || shared || has(&args, "--moe-cache-mib") { file } else { (file - card_bytes).max(0.0) };
        args.extend(["--cache-ram".into(), x::ram_cache_mib(f.free_ram.min(f.container_free), brain_ram, keep).to_string()]);
    }
    if !has_any(&args, &["--chat-template", "--chat-template-file"]) {
        if let Some(t) = x::template_for(lc, model, &gguf_file, mem.forced_templates.iter().any(|m| m == model), &f.template_dir) {
            args.extend(["--chat-template-file".into(), t.to_string_lossy().into_owned()]);
        }
    }
    let done = |args: Vec<String>, env: Env, cond: Cond| Ok(Built { args, tune_env: env, cond, gguf: gguf_file.clone(), hot_env: hot_env.clone(), notes: notes.clone(), step_fit_can, engine_plans: plans_all, size: Some(c_u).filter(|c| sized && *c > 0) });
    // Speculative decoding: MTP or a draft brain picked for this brain (the Lab), then the one draft for every brain.
    let tb = &lc["turbo"][model];
    // tb.max || 8, then whole numbers only (draftNumArgs)
    let tmax = || if truthy(&tb["max"]) { int(&tb["max"]) } else { Some(8) };
    if truthy(&tb["on"]) && !cpu && (truthy(&tb["mtp"]) || (truthy(&tb["draft"]) && tb["draft"] != model)) {
        let guess = if truthy(&tb["mtp"]) { x::mtp_args(&gguf_file) } else { vec![] };
        if truthy(&tb["mtp"]) && (guess.is_empty() || !x::mtp_engine_ready(info.as_ref(), be)) {
            return done(args, env, cond);
        }
        if truthy(&tb["mtp"]) {
            args.extend(guess);
            args.extend(x::draft_num_args(build, tmax(), None));
        } else if let Ok(d) = resolve(cfg, &js_str(&tb["draft"])) {
            args.extend(["-md".into(), d.gguf.to_string_lossy().into_owned()]);
            args.extend(x::draft_num_args(build, tmax(), Some(0)));
            args.extend(sv(&["-ngld", "99"]));
        }
        let kg = x::keep_guesses_args(cfg, &args, be);
        args.extend(kg);
        return done(args, env, cond);
    }
    let d = &lc["draft"];
    if truthy(&d["model"]) && d["model"] != model && d["enabled"] != Value::Bool(false) && !cpu {
        let dm = js_str(&d["model"]);
        let draft = if Path::new(&dm).is_absolute() || dm.to_lowercase().ends_with(".gguf") { dm } else { resolve(cfg, &dm)?.gguf.to_string_lossy().into_owned() };
        let or = |v: &Value, d: i64| if v.is_null() { Some(d) } else { int(v) };
        args.extend(["-md".into(), draft]);
        args.extend(x::draft_num_args(build, or(&d["max"], 16), or(&d["min"], 1)));
        args.extend(["-ngld".into(), if d["ngld"].is_null() { "99".into() } else { js_str(&d["ngld"]) }]);
    }
    if plans_all {
        args.extend(x::planned_guess_args(cfg, info.as_ref(), &gguf_file, &args));
    } else {
        // Qwen 4's head crashes Lamplight before 49 (extras::QWEN4_MTP_FROM_BUILD), so it is not asked of those.
        let guesser = if cpu || (cond.chat > 0 && !cond.apu) || !x::mtp_engine_ready(info.as_ref(), be) || x::mtp_slower(info.as_ref()) { vec![] } else { x::mtp_args(&gguf_file) };
        let max = x::has_lookup_table(info.as_ref()).then(|| x::table_guesses(&args));
        let ev = x::everyday_turbo_args(cfg, build, &args, cpu, &guesser, max);
        let any = !ev.is_empty();
        args.extend(ev);
        if any && be > 0 && !x::repeat_guesser(info.as_ref(), &args, be) {
            let g = x::spec_gate_env(&env);
            env.extend(g);
        }
        if args.windows(2).any(|w| w[0] == "--spec-type" && w[1].split(',').any(|t| t == "draft-mtp")) {
            let s = x::mtp_spare_env(&env, cond.load);
            env.extend(s);
        }
        let guessing = args.windows(2).any(|w| w[0] == "--spec-type" || w[0] == "-md");
        let g = x::guess_dial_env(cfg, &env, guessing);
        env.extend(g);
    }
    if cond.spare_mib > 0 && env.get("LLAMA_MOE_CACHE_FILL").map(String::as_str) == Some("1") && !tune.env.contains_key("LLAMA_MOE_CACHE_FILL_SPARE_MIB") {
        let now = env.get("LLAMA_MOE_CACHE_FILL_SPARE_MIB").map(|v| x_num(v)).filter(|v| v.is_finite() && *v != 0.0).unwrap_or(512.0);
        if cond.spare_mib as f64 > now {
            env.insert("LLAMA_MOE_CACHE_FILL_SPARE_MIB".into(), cond.spare_mib.to_string());
        }
    }
    {
        let rb = args.iter().position(|a| a == "--mmproj").and_then(|i| args.get(i + 1)).map(|p| file_size(Path::new(p)) as u64).unwrap_or(0);
        let rs = x::reader_spare_env(&env, &tune.env, rb);
        env.extend(rs);
    }
    let cg = x::copy_guess_args(cfg, build, &args);
    args.extend(cg);
    // An engine that plans for itself uses the model's MTP head without being told on the command line.
    let mut guessing = args.clone();
    if plans_all && !has(&args, "--spec-type") {
        guessing.extend(x::mtp_args(&gguf_file));
    }
    args.extend(x::keep_guesses_args(cfg, &guessing, be));
    done(args, env, cond)
}

/// llamacpp.js besideThreads: half the processor's cores (half the logical ones on an AMD or Intel processor with two
/// threads per core), at least two.
pub fn beside_threads(cpus: usize, cpu_model: &str) -> usize {
    let logical = if cpus == 0 { 2 } else { cpus };
    let m = cpu_model.to_lowercase();
    let pairs = (m.contains("amd") || m.contains("intel")) && logical % 2 == 0 && logical >= 4;
    2usize.max((if pairs { logical / 2 } else { logical }) / 2)
}

impl Memory {
    fn eye_shut(&self, model: &str) -> bool {
        self.eyes_shut.contains(model)
    }
}

/// The keys the engine is started with on top of Bob's own environment (startEngineNow), given that environment.
/// Returns only what is added or changed.
#[allow(clippy::too_many_arguments)]
pub fn start_env(cfg: &Value, model: &str, ctx: Option<u64>, built: &Built, card: Option<&str>, parent: &Env, exe: &Path, f: &Facts) -> Env {
    let args = &built.args;
    let be = be_no(exe);
    let mut env = parent.clone();
    if card == Some("none") {
        env.insert("CUDA_VISIBLE_DEVICES".into(), "-1".into());
    }
    if has(args, "--moe-cache-mib") && x::turbo_standins(cfg) {
        env.extend([("LLAMA_MOE_STANDIN".to_string(), "rank".to_string()), ("LLAMA_MOE_STANDIN_MAX".into(), "2".into())]);
    } else if has(args, "--moe-cache-mib") && x::turbo_drive_standins(cfg) {
        env.insert("LLAMA_MOE_STANDIN".into(), "drive".into());
    }
    env.extend(x::keep_guesses_env(cfg, args, be));
    if card != Some("none") && !built.engine_plans {
        env.extend(x::copy_per_pass_env(cfg, be));
    }
    env.extend(built.tune_env.clone());
    if has(args, "--moe-cache-mib") && built.hot_env.contains_key(x::RANKING_ENV) {
        env.extend(built.hot_env.clone());
    }
    let c = num(Some(&ctx_value(ctx, cfg)));
    env.extend(x::tiers_env(cfg, model, c, f.caps, args));
    env.extend(x::sink_env(cfg, model, c, f.caps, args));
    // Without it the engine picks over the flags of an app that sets the refusal dial, as it did before 60. Also where
    // the launcher plans (built-in graphics, the processor), so its size, step and memory type stay whole.
    if be >= x::PLANS_ALL_FROM_BE {
        env.entry(x::HAND_KEY.into()).or_insert_with(|| "1".into());
    }
    if !built.engine_plans {
        let rr = x::register_ram_env(&env, &f.platform, args, card == Some("none"));
        env.extend(rr);
    }
    let db = x::doorbell_env(&env);
    env.extend(db);
    // libDirEnv: Linux finds the engine's own libraries beside it
    if ["linux", "android", "freebsd"].contains(&f.platform.as_str()) {
        if let Some(dir) = exe.parent().map(|d| d.to_string_lossy().into_owned()).filter(|d| !d.is_empty() && d != ".") {
            let old = env.get("LD_LIBRARY_PATH").cloned().unwrap_or_default();
            if !old.split(':').any(|p| p == dir) {
                env.insert("LD_LIBRARY_PATH".into(), if old.is_empty() { dir } else { format!("{dir}:{old}") });
            }
        }
    }
    env.into_iter().filter(|(k, v)| parent.get(k) != Some(v)).collect()
}

/// config.js pickLlamaExe: which llama-server Bob uses. A program set by hand outside his folders wins; then Lamplight
/// in his home (unless switched off); then his own llama.cpp; on Linux one on the PATH; else where his own would be.
pub fn pick_exe(configured: &str, agent_dir: &Path, brain_engine: Option<bool>, platform: &str, exists: &dyn Fn(&Path) -> bool, on_path: &dyn Fn(&str) -> Option<PathBuf>) -> PathBuf {
    let everyday = agent_dir.join("llama.cpp");
    let be = agent_dir.join("brain-engine");
    let within = |dir: &Path, p: &Path| p.strip_prefix(dir).is_ok();
    let conf = (!configured.is_empty()).then(|| PathBuf::from(configured));
    if let Some(c) = &conf {
        if exists(c) && !within(&everyday, c) && !within(&be, c) {
            return c.clone();
        }
    }
    let name = if platform == "win32" { "llama-server.exe" } else { "llama-server" };
    let look = |dir: &Path, subs: &[&str]| subs.iter().map(|s| if s.is_empty() { dir.join(name) } else { dir.join(s).join(name) }).find(|p| exists(p));
    if brain_engine != Some(false) {
        if let Some(p) = look(&be, &["", "bin"]) {
            return p;
        }
    }
    if let Some(c) = &conf {
        if exists(c) && within(&everyday, c) {
            return c.clone();
        }
    }
    if let Some(p) = look(&everyday, &["", "bin", "Release", "build/bin"]) {
        return p;
    }
    if platform == "linux" {
        if let Some(q) = on_path(name) {
            return q;
        }
    }
    match conf {
        Some(c) if !within(&be, &c) => c,
        _ => everyday.join(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_model_with_a_separate_table_gets_both_and_is_placed_by_its_real_size() {
        use crate::engine::parts::tests::{deepseek, engram, temp};
        let d = temp("args");
        let gguf = deepseek(&d);
        std::fs::write(d.join("llama-server"), "").unwrap();
        std::fs::write(d.join("libggml-cuda.so"), "").unwrap();
        let engine = |be: u64| std::fs::write(d.join("bob-brainengine.json"), format!(r#"{{"version":"lamplight-{be}b12359"}}"#)).unwrap();
        engine(56);
        let gb = 1024f64.powi(3);
        let facts = |ram: f64, help: &str| Facts { free_ram: ram * gb * 0.8, container_free: f64::INFINITY, total_ram: ram * gb, cpus: 8, cpu_model: String::new(), arm: false, platform: "win32".into(), caps: Caps::default(), help: Some(help.into()), version: None, container_limit: None, on_battery: false, template_dir: PathBuf::new() };
        let exe = d.join("llama-server");
        let cfg = |card: f64| serde_json::json!({ "gpuVramGB": card, "dataDir": d.to_string_lossy(), "llamacpp": { "models": { "ds": gguf.to_string_lossy() } } });
        let build = |card: f64, ram: f64, help: &str| build_args(&cfg(card), "ds", Some(32768), false, None, 8091, &exe, &facts(ram, help), &Memory::default());
        const HELP: &str = "--ple FNAME --fit [on|off] --load-mode";
        let val = |b: &Built, k: &str| b.args.iter().rposition(|a| a == k).map(|i| b.args[i + 1].clone()).unwrap_or_default();

        assert!(build(16.0, 32.0, HELP).unwrap_err().contains("file for DS-1214"));
        let table = engram(&d, "DS-1214-Engram-IQ4_NL.gguf", "DS-1214 Engram tables", 110_000_000_000);
        assert!(build(16.0, 32.0, "--fit").unwrap_err().contains("newer engine"));
        let b = build(16.0, 32.0, HELP).unwrap();
        assert_eq!((val(&b, "-m"), val(&b, "--ple")), (gguf.to_string_lossy().into_owned(), table.to_string_lossy().into_owned()));
        assert_eq!((val(&b, "--fit").as_str(), val(&b, "-ngl").as_str(), val(&b, "-ub").as_str(), val(&b, "--moe-cache-mib").as_str()), ("off", "999", "2048", "1024"), "{:?}", b.args);
        assert!(has(&b.args, "--cpu-moe") && b.args.iter().filter(|a| *a == "--no-repack").count() == 1);
        assert_eq!((b.tune_env["LLAMA_GUPPI"].as_str(), b.tune_env["LLAMA_MOE_CACHE_FILL_SPARE_MIB"].as_str()), ("0", "1936"));
        assert_eq!((b.tune_env["LLAMA_MOE_DRIVE"].as_str(), b.tune_env["LLAMA_MOE_RAM_CACHE_MIB"].as_str(), b.tune_env["LLAMA_MOE_RAM_CACHE_FREE_MIB"].as_str()), ("1", "8192", "3072"));
        assert!(!build(16.0, 512.0, HELP).unwrap().tune_env.contains_key("LLAMA_MOE_DRIVE"), "with memory for all of it, nothing is read from the drive");
        // The table is never read into memory, however much there is, and a card with room for the rest takes it all.
        let b = build(192.0, 512.0, HELP).unwrap();
        assert!(!has(&b.args, "--load-mode") && !has(&b.args, "--cpu-moe") && val(&b, "-ngl") == "999", "{:?}", b.args);
        // The next Lamplight reads every part and plans for itself.
        engine(57);
        let b = build(16.0, 32.0, HELP).unwrap();
        assert!(val(&b, "--fit") == "on" && !b.tune_env.contains_key("LLAMA_GUPPI") && has(&b.args, "--ple"), "{:?}", b.args);
        assert!(!b.tune_env.keys().any(|k| k.starts_with("LLAMA_MOE")), "{:?}", b.tune_env);
        // Its cache too, with the expert cache switched on; an engine from before still gets ours.
        let hot = |be: u64| {
            engine(be);
            let mut c = cfg(16.0);
            c["hotExperts"] = Value::Bool(true);
            std::fs::write(d.join("one.gguf"), "").unwrap();
            c["llamacpp"]["models"]["one"] = Value::from(d.join("one.gguf").to_string_lossy());
            has(&build_args(&c, "one", Some(32768), false, None, 8091, &exe, &Facts { version: Some("version: 12359 (a912d7de)".into()), ..facts(32.0, HELP) }, &Memory::default()).unwrap().args, "--moe-cache-mib")
        };
        assert_eq!((hot(56), hot(57)), (true, false));
        std::fs::remove_file(d.join("DS-1214-IQ1_M-00001-of-00003.gguf")).unwrap();
        std::fs::remove_file(d.join("DS-1214-IQ1_M-00002-of-00003.gguf")).unwrap();
        assert!(build(16.0, 32.0, HELP).unwrap_err().contains("parts 1, 2 of 3 are missing"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_vulkan_build_is_told_apart_from_a_cuda_one() {
        let d = std::env::temp_dir().join(format!("ls-vk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("llama-server.exe");
        assert!(!vulkan_build(&exe));
        std::fs::write(d.join("ggml-vulkan.dll"), b"").unwrap();
        assert!(vulkan_build(&exe));
        std::fs::write(d.join("ggml-cuda.dll"), b"").unwrap();
        assert!(!vulkan_build(&exe));
        // Gemma 4's fault: only on CUDA, only on Lamplight 55.
        let info = |arch: &str| {
            let f = d.join(format!("{arch}.gguf"));
            gguf::write_fixture(&f, &[("general.architecture".to_string(), serde_json::json!(arch))], &[], 4096).unwrap();
            gguf::info(&f)
        };
        let (gemma, qwen) = (info("gemma4"), info("qwen4exp"));
        assert!(gemma4_fault(gemma.as_ref(), 55, &exe));
        assert!(!gemma4_fault(gemma.as_ref(), 54, &exe) && !gemma4_fault(gemma.as_ref(), 56, &exe) && !gemma4_fault(qwen.as_ref(), 55, &exe) && !gemma4_fault(None, 55, &exe));
        std::fs::remove_file(d.join("ggml-cuda.dll")).unwrap();
        assert!(!gemma4_fault(gemma.as_ref(), 55, &exe));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_build_comes_from_the_engines_version_when_no_marker_names_it() {
        assert_eq!(version_build(Some("ggml_cuda_init: found 1 CUDA devices\nversion: 12617 (a60927d)\nbuilt with MSVC")), 12617);
        assert_eq!(version_build(Some("version: 0324")), 324);
        assert_eq!(version_build(Some("no number here")), 0);
        assert_eq!(version_build(Some("version: 1.0.0-dev (build 12708, commit a60927dff)")), 12708);
        assert_eq!(version_build(Some("version: 1.0.0-dev")), 0);
        assert_eq!(version_build(None), 0);
    }

    #[test]
    fn an_embedding_server_gets_its_own_sizes_not_the_chats() {
        let d = std::env::temp_dir().join(format!("ls-vectors-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let model = |name: &str, arch: &str, ctx: u64, pooling: Option<u64>| {
            let mut kv = vec![("general.architecture".to_string(), serde_json::json!(arch)), (format!("{arch}.context_length"), serde_json::json!(ctx))];
            kv.extend(pooling.map(|p| (format!("{arch}.pooling_type"), serde_json::json!(p))));
            let f = d.join(name);
            gguf::write_fixture(&f, &kv, &[], 4096).unwrap();
            f
        };
        let gb = 1024f64.powi(3);
        let line = |file: &Path, free: f64, help: Option<&str>| {
            let f = Facts { free_ram: free * gb, container_free: f64::INFINITY, total_ram: 32.0 * gb, cpus: 8, cpu_model: String::new(), arm: false, platform: "linux".into(), caps: Caps::default(), help: help.map(str::to_string), version: None, container_limit: None, on_battery: false, template_dir: PathBuf::new() };
            let mut a = sv(&["-m", "x", "-c", "32768", "-ngl", "0", "-b", "512", "-ub", "512", "-np", "1", "--cache-reuse", "256", "--cache-ram", "8192"]);
            for_vectors(&mut a, file, &f);
            a[2..].join(" ")
        };
        let qwen = model("qwen.gguf", "qwen3", 32768, Some(3));
        assert_eq!(line(&qwen, 16.0, None), "-ngl 0 -c 8192 -b 2048 -ub 2048 -np 16 --kv-unified --embedding");
        assert_eq!(line(&qwen, 2.0, None), "-ngl 0 -c 2048 -b 2048 -ub 2048 -np 4 --kv-unified --embedding");
        assert_eq!(line(&qwen, 16.0, Some("an engine without it")), "-ngl 0 -c 8192 -b 2048 -ub 2048 -np 4 --embedding");
        // A model made for 512 tokens is never given more: it refuses a longer piece instead of reading past its end.
        assert_eq!(line(&model("bert.gguf", "bert", 512, None), 16.0, None), "-ngl 0 -c 2048 -b 512 -ub 512 -np 16 --kv-unified --embedding --pooling mean");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_added_model_is_found_from_the_list_and_called_by_its_name() {
        let d = std::env::temp_dir().join(format!("ls-own-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("small.gguf");
        let cfg = serde_json::json!({ "llamacpp": { "models": {}, "ollamaModelsDir": d }, "ownModels": [{ "id": "own-hf-256x23b", "name": "Small WICK-3", "gguf": file }] });
        // Listed, with no entry in llamacpp.models: never looked for in Ollama's folder.
        assert_eq!(resolve(&cfg, "own-hf-256x23b").unwrap(), Files { gguf: file.clone(), mmproj: None, args: None });
        assert_eq!((shown_name(&cfg, "own-hf-256x23b"), shown_name(&cfg, "qwen3.6:27b")), ("Small WICK-3".into(), "qwen3.6:27b".into()));
        // An entry made by Make default still wins, with its own flags.
        let mut picked = cfg.clone();
        picked["llamacpp"]["models"]["own-hf-256x23b"] = serde_json::json!({ "gguf": file, "args": ["-fa", "on"] });
        assert_eq!(resolve(&picked, "own-hf-256x23b").unwrap().args, Some(sv(&["-fa", "on"])));
        // Taken off the list: said plainly, with no folder that never held it.
        let gone = resolve(&cfg, "own-other").unwrap_err();
        assert!(gone.contains("list of added models") && !gone.contains("manifests"), "{gone}");
        // Its file has gone: named by the name on the list, with the place it was.
        let facts = Facts { free_ram: 0.0, container_free: f64::INFINITY, total_ram: 0.0, cpus: 4, cpu_model: String::new(), arm: false, platform: "linux".into(), caps: Caps::default(), help: None, version: None, container_limit: None, on_battery: false, template_dir: PathBuf::new() };
        let why = build_args(&cfg, "own-hf-256x23b", None, true, None, 8091, &d.join("llama-server"), &facts, &Memory::default()).unwrap_err();
        assert!(why.starts_with("I can't find the model files for Small WICK-3: ") && why.contains("small.gguf"), "{why}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lamplight_names_and_help_text() {
        assert_eq!(be_number("brain-engine-47b12359"), 47);
        assert_eq!(be_number("lamplight-48b12359"), 48);
        assert_eq!(be_number("lamplight-b12359"), 0);
        assert_eq!(be_number("brain-engine-v4"), 4);
        assert_eq!(be_number("brain-engine-b12282"), 0);
        assert_eq!(be_number("b12359"), 0);
        let help = "--cache-type-v TYPE  KV cache data type for V\n                     allowed values: f32, f16, q8_0,\n                     q4_0, q3_0, q2_kv\n                     (env: LLAMA_KV_TIERS)\n-fa";
        assert!(help_has_kv(help, "q3_0"));
        assert!(help_has_kv(help, "q2_kv"));
        assert!(!help_has_kv(help, "q5_1"));
        assert_eq!(load_flag(0, Some("--no-mmap  do not memory-map")), Some("no-mmap"));
        assert_eq!(load_flag(12032, None), Some("load-mode"));
        assert_eq!(load_flag(0, None), None);
    }
}
