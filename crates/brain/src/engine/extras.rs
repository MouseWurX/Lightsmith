// The engine's switches and levers, one small pure function each, ported from Bob's src/engine-extras.js,
// engine-tuning.js, conductor.js, step-fit.js, tuning.js, chat-places.js, brain-place.js, model-ctx.js and
// model-family.js. The computer comes in as arguments (free memory, processors, the battery), so nothing here reads it.

use super::gguf;
use super::js::{at, int, is_true, js_num, num, pos_int};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Env = BTreeMap<String, String>;

pub fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}
pub fn has_any(args: &[String], flags: &[&str]) -> bool {
    args.iter().any(|a| flags.contains(&a.as_str()))
}
pub fn sv(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}
/// The value after a flag (its first place), or "".
pub fn after<'a>(args: &'a [String], flag: &str) -> &'a str {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str).unwrap_or("")
}
fn env_set(env: &Env, k: &str) -> bool {
    env.get(k).is_some_and(|v| !v.is_empty())
}

// ---------- engine-extras.js ----------

pub const NEW_SPEC_FLAGS: u64 = 9535;
pub fn new_spec_flags(build: u64) -> bool {
    !(build > 0 && build < NEW_SPEC_FLAGS)
}
pub fn draft_num_args(build: u64, max: Option<i64>, min: Option<i64>) -> Vec<String> {
    let n = new_spec_flags(build);
    let mut out = vec![];
    if let Some(m) = max.filter(|m| *m > 0) {
        out.extend([if n { "--spec-draft-n-max" } else { "--draft-max" }.to_string(), m.to_string()]);
    }
    if let Some(m) = min.filter(|m| *m >= 0) {
        out.extend([if n { "--spec-draft-n-min" } else { "--draft-min" }.to_string(), m.to_string()]);
    }
    out
}
const DRAFT_BRAIN: &[&str] = &["-md", "--model-draft", "--spec-draft-model", "--spec-draft-hf", "-hfd"];
pub fn spec_types(args: &[String]) -> Vec<String> {
    let mut out = vec![];
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == "--spec-type" {
            out.extend(args[i + 1].split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()));
        }
    }
    out
}
/// Guessing ahead on an engine that plans it: only what a person chose. With the setting off the engine is told so. The
/// copy guesser is added to the model's own head, which naming one guesser alone would switch off. The engine finds an
/// MTP head in a file beside the model itself, by the same "mtp" in its name as mtp_sidecar.
pub fn planned_guess_args(cfg: &Value, info: Option<&gguf::Info>, gguf_file: &Path, args: &[String]) -> Vec<String> {
    if has(args, "--spec-type") || has_any(args, DRAFT_BRAIN) {
        return vec![];
    }
    let copy = is_true(&cfg["copyGuess"]);
    if cfg["turboEveryday"] == Value::Bool(false) {
        return sv(&["--spec-type", if copy { "ngram-mod" } else { "none" }]);
    }
    if !copy {
        return vec![];
    }
    let mut own = if mtp_slower(info) { vec![] } else { mtp_args(gguf_file) };
    match own.get_mut(1) {
        Some(t) => t.push_str(",ngram-mod"),
        None => own = sv(&["--spec-type", "ngram-mod"]),
    }
    own
}
pub fn copy_guess_args(cfg: &Value, build: u64, args: &[String]) -> Vec<String> {
    if !is_true(&cfg["copyGuess"]) || !new_spec_flags(build) {
        return vec![];
    }
    let types = spec_types(args);
    if types.iter().any(|t| t == "ngram-mod") {
        return vec![];
    }
    let mtp = types.iter().any(|t| t == "draft-mtp");
    if !mtp && (!types.is_empty() || has_any(args, DRAFT_BRAIN)) {
        return vec![];
    }
    sv(&["--spec-type", "ngram-mod"])
}

const READING_PICKS: &[&str] = &["normal", "faster", "fastest", "auto"];
pub fn reading_pick(cfg: &Value, model: &str) -> String {
    let p = at(cfg, &["readingFor", model]).as_str().filter(|p| READING_PICKS.contains(p));
    p.or_else(|| cfg["readingSpeed"].as_str().filter(|p| READING_PICKS.contains(p))).unwrap_or("normal").to_string()
}
/// Reading speed on "Automatic": the step comes from the card's size and the last prompts, not from a person.
pub fn reading_is_auto(cfg: &Value, model: &str) -> bool {
    reading_pick(cfg, model) == "auto"
}
/// The reading step Auto or the pick chooses (0 = the engine's own).
pub fn reading_steps(cfg: &Value, recent: &[f64], model: &str) -> u64 {
    match reading_pick(cfg, model).as_str() {
        "faster" => 2048,
        "fastest" => 4096,
        "auto" => {
            if is_true(&cfg["sharedGraphics"]) {
                return 0;
            }
            let gb = card_gb(cfg);
            if gb < 6.0 {
                return 0;
            }
            if gb < 12.0 {
                return 2048;
            }
            let ok: Vec<f64> = recent.iter().copied().filter(|n| n.is_finite() && *n > 0.0).collect();
            let last = &ok[ok.len().saturating_sub(3)..];
            if last.len() == 3 && last.iter().all(|n| *n < 4096.0) {
                2048
            } else {
                4096
            }
        }
        _ => 0,
    }
}
/// readingArgs: `hand_set` is a batch or micro-batch set by hand.
pub fn reading_args(cfg: &Value, cpu: bool, hand_set: bool, recent: &[f64], model: &str) -> Vec<String> {
    let n = reading_steps(cfg, recent, model);
    if n == 0 || cpu || hand_set {
        return vec![];
    }
    vec!["-b".into(), n.to_string(), "-ub".into(), n.to_string()]
}

fn stem(n: &str) -> String {
    let lower = n.to_lowercase();
    let s = lower.strip_suffix(".gguf").unwrap_or(&lower).to_string();
    // -0*1-of-\d+$
    if let Some(i) = s.rfind("-of-") {
        let (head, tail) = (&s[..i], &s[i + 4..]);
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            if let Some(j) = head.rfind('-') {
                let part = &head[j + 1..];
                if !part.is_empty() && part.chars().all(|c| c == '0' || c == '1') && part.ends_with('1') && part.trim_start_matches('0') == "1" {
                    return head[..j].to_string();
                }
            }
        }
    }
    s
}
fn sep(c: char) -> bool {
    c == '-' || c == '_' || c == '.'
}
/// /(^|[-_.])mtp[-_.]/i: where the first such "mtp" is, as (start of the match, end of the match).
fn mtp_mark(n: &str) -> Option<(usize, usize)> {
    let l = n.to_lowercase();
    let b = l.as_bytes();
    let mut i = 0;
    while let Some(k) = l[i..].find("mtp") {
        let p = i + k;
        let before_ok = p == 0 || sep(b[p - 1] as char);
        let after_ok = b.get(p + 3).is_some_and(|c| sep(*c as char));
        if before_ok && after_ok {
            return Some((if p == 0 { 0 } else { p - 1 }, p + 4));
        }
        i = p + 1;
    }
    None
}
/// /-0*([2-9]|\d{2,})-of-\d+\.gguf$/i: a later part of a split file.
fn later_part(n: &str) -> bool {
    let l = n.to_lowercase();
    let Some(s) = l.strip_suffix(".gguf") else { return false };
    let Some(i) = s.rfind("-of-") else { return false };
    let tail = &s[i + 4..];
    if tail.is_empty() || !tail.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let head = &s[..i];
    let Some(j) = head.rfind('-') else { return false };
    let part = head[j + 1..].trim_start_matches('0');
    !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()) && (part.len() >= 2 || part.as_bytes()[0] >= b'2')
}
/// A guesser file beside the brain ("mtp-<name>.gguf"), or None.
pub fn mtp_sidecar(gguf_file: &Path) -> Option<PathBuf> {
    let dir = gguf_file.parent()?;
    let me = gguf_file.file_name()?.to_string_lossy().into_owned();
    let names: Vec<String> = std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let arch = gguf::info(gguf_file).map(|i| i.arch).unwrap_or_default();
    let like = |a: &str, b: &str| a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let want = stem(&me);
    let mut found: Vec<(String, usize, usize)> = names
        .iter()
        .enumerate()
        .filter(|(_, n)| **n != me && n.to_lowercase().ends_with(".gguf") && mtp_mark(n).is_some() && !later_part(n))
        .map(|(i, n)| {
            let s = stem(n);
            let cut = match mtp_mark(&s) {
                Some((a, b)) => format!("{}{}", &s[..a], &s[b..]),
                None => s,
            };
            (n.clone(), like(&cut, &want), i)
        })
        .collect();
    // Array.sort is stable: equal scores keep the folder's order.
    found.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    for (n, _, _) in found {
        let f = dir.join(&n);
        if let Some(i) = gguf::info(&f) {
            if i.mtp > 0 && (arch.is_empty() || i.arch.is_empty() || i.arch == arch) {
                return Some(f);
            }
        }
    }
    None
}
/// The guesser's arguments: its own head, or the file beside it; [] when there is none.
pub fn mtp_args(gguf_file: &Path) -> Vec<String> {
    if gguf::info(gguf_file).is_some_and(|i| i.mtp > 0) {
        return sv(&["--spec-type", "draft-mtp"]);
    }
    match mtp_sidecar(gguf_file) {
        Some(side) => vec!["--spec-type".into(), "draft-mtp".into(), "-md".into(), side.to_string_lossy().into_owned()],
        None => vec![],
    }
}
/// Lamplight's first release that runs Qwen 4's (qwen4exp) MTP head (its own release number, be_no). Dec 6 2026 on
/// On the desktop, builds 12614 and 12617 (up to Lamplight 48) left during the fit step, and with --fit off crashed (access
/// violation) once the model was in, every time `--spec-type draft-mtp` was given. Lamplight 49 carries the fix
/// (patch 0300, cuda-arange-check, per its PATCHES-Lamplight.md). Speed gain unproven in our lab, as we have yet to test.
pub const QWEN4_MTP_FROM_BUILD: Option<u64> = Some(49);
/// The engine can run this model's MTP head (false only for Qwen 4 before the fixed Lamplight). `be` is Lamplight's
/// own release number (be_no).
pub fn mtp_engine_ready(info: Option<&gguf::Info>, be: u64) -> bool {
    if !info.is_some_and(|i| i.arch.eq_ignore_ascii_case("qwen4exp")) {
        return true;
    }
    matches!(QWEN4_MTP_FROM_BUILD, Some(n) if be >= n)
}
pub const TURBO_EVERYDAY_MAX: i64 = 3;
/// Lamplight's first release whose own memory plan adds a repeat guesser beside Qwen 4's MTP head. The gate pauses that
/// guesser too, so it isn't set there (Lamplight's ask, Dec 27 2026). A gate set by hand in Engine tuning stays.
pub const QWEN4_REPEAT_FROM_BUILD: u64 = 59;
/// Whether the engine guesses repeats beside this model's MTP head.
pub fn repeat_guesser(info: Option<&gguf::Info>, args: &[String], be: u64) -> bool {
    be >= QWEN4_REPEAT_FROM_BUILD
        && info.is_some_and(|i| i.arch.eq_ignore_ascii_case("qwen4exp"))
        && args.windows(2).any(|w| w[0] == "--spec-type" && w[1].split(',').any(|t| t == "draft-mtp"))
}
/// Fewer guesses where few are taken: Lamplight stops guessing below this share accepted.
pub fn spec_gate_env(env: &Env) -> Env {
    if env.contains_key("LLAMA_SPEC_GATE") && !env["LLAMA_SPEC_GATE"].is_empty() {
        return Env::new();
    }
    Env::from([("LLAMA_SPEC_GATE".into(), "0.3".into())])
}
/// Dec 4 2026 (Unsloth's Qwen 4 guide), engine-extras.js tableGuesses: a lookup-table brain's own guesser (Qwen 4)
/// guesses 1 word when part of the brain sits in RAM (2 ran slower there), 2 when it is all on the card.
pub fn table_guesses(args: &[String]) -> i64 {
    if has_any(args, &["--fit", "--n-cpu-moe", "-ncmoe", "--cpu-moe", "-ot", "--override-tensor"]) {
        1
    } else {
        2
    }
}
/// model-family.js hasLookupTable: a brain whose big lookup table (Qwen 4's and Flash-Next's n-gram table) the
/// engine reads from the drive as words need it, which works only while the file is memory-mapped.
pub fn has_lookup_table(info: Option<&gguf::Info>) -> bool {
    info.is_some_and(|i| i.arch.to_lowercase() == "qwen4exp" || i.wants_table)
}
pub fn everyday_turbo_args(cfg: &Value, build: u64, args: &[String], cpu: bool, guesser: &[String], max: Option<i64>) -> Vec<String> {
    if cfg["turboEveryday"] == Value::Bool(false) || cpu || guesser.is_empty() || !new_spec_flags(build) {
        return vec![];
    }
    if has_any(args, &["--spec-type", "-md", "--model-draft", "--spec-draft-model", "--spec-draft-hf", "-hfd"]) {
        return vec![];
    }
    let mut out = guesser.to_vec();
    out.extend(draft_num_args(build, Some(max.unwrap_or(TURBO_EVERYDAY_MAX)), None));
    out
}
/// containerThreads: `limit` is the container's processor limit (containerCpus), read by the caller.
pub fn container_threads(cfg: &Value, cpus: usize, limit: Option<i64>) -> Option<i64> {
    if !is_true(at(cfg, &["llamacpp", "containerThreads"])) {
        return None;
    }
    limit.filter(|l| *l > 0 && (*l as usize) < cpus)
}
pub fn lock_room(total: f64, free: f64, ram_part: f64, platform: &str, arm: bool) -> bool {
    if platform == "android" || (platform == "linux" && arm) {
        return false;
    }
    if total < 16.0 * 1024f64.powi(3) {
        return false;
    }
    let floor = (4.0 * 1024f64.powi(3)).max((total / 4.0).floor());
    free - ram_part.max(0.0) >= floor
}
const PARTLY_IN_RAM: &[&str] = &["--fit", "--n-cpu-moe", "-ncmoe", "--cpu-moe", "-ot", "--override-tensor"];
pub fn lock_memory_args(cfg: &Value, args: &[String], cpu: bool, room_ok: bool) -> Vec<String> {
    if !is_true(&cfg["lockBrainMemory"]) || cpu || has(args, "--mlock") || !room_ok {
        return vec![];
    }
    if has_any(args, PARTLY_IN_RAM) {
        sv(&["--mlock"])
    } else {
        vec![]
    }
}

/// What the engine's --help said it has (kvCaps).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Caps {
    pub q3: bool,
    pub q2: bool,
    pub tiers: bool,
    pub sink: bool,
}
const TURBO_MEMS: &[&str] = &["smallest", "small", "progressive", "progressive2", "progressive83", "progressive84", "progressive82"];
pub fn turbo_mem(cfg: &Value) -> String {
    cfg["turboMem"].as_str().filter(|t| TURBO_MEMS.contains(t)).unwrap_or("small").to_string()
}
pub fn mem_type_of(cfg: &Value, model: &str, c: Caps) -> &'static str {
    let t = if is_true(&cfg["turbo"]) { turbo_mem(cfg) } else { at(cfg, &["brainMemType", model]).as_str().unwrap_or("").to_string() };
    match t.as_str() {
        "smallest" => {
            if c.q3 {
                "smallest"
            } else {
                "small"
            }
        }
        "progressive" | "progressive2" | "progressive83" => {
            if c.q3 && c.tiers {
                match t.as_str() {
                    "progressive" => "progressive",
                    "progressive2" => "progressive2",
                    _ => "progressive83",
                }
            } else {
                "small"
            }
        }
        "progressive84" => {
            if c.tiers {
                "progressive84"
            } else {
                "small"
            }
        }
        "progressive82" => {
            if !is_true(&cfg["turbo"]) {
                "standard"
            } else if c.q2 && c.tiers {
                "progressive82"
            } else {
                "small"
            }
        }
        "sharp" => "sharp",
        "small" => "small",
        _ => "standard",
    }
}
/// public/mem-types.js: the -ctk and -ctv type of each memory type.
pub fn mem_kv(t: &str) -> &'static str {
    match t {
        "sharp" => "f16",
        "small" | "progressive84" => "q4_0",
        "smallest" | "progressive" | "progressive2" | "progressive83" => "q3_0",
        "progressive82" => "q2_kv",
        _ => "q8_0",
    }
}
/// memArgs: `hand` is llamacpp.args when it is a list.
pub fn mem_args(cfg: &Value, model: &str, hand: Option<&[String]>, c: Caps) -> Vec<String> {
    let ty = mem_type_of(cfg, model, c);
    let k = mem_kv(ty);
    let Some(hand) = hand else { return vec!["-fa".into(), "on".into(), "-ctk".into(), k.into(), "-ctv".into(), k.into()] };
    if ty == "standard" {
        return hand.to_vec();
    }
    let mut out = vec![];
    let mut i = 0;
    while i < hand.len() {
        if ["-ctk", "--cache-type-k", "-ctv", "--cache-type-v"].contains(&hand[i].as_str()) {
            i += 2;
            continue;
        }
        out.push(hand[i].clone());
        i += 1;
    }
    if !has(&out, "-fa") && !has(&out, "--flash-attn") {
        out.extend(sv(&["-fa", "on"]));
    }
    out.extend(["-ctk".into(), k.into(), "-ctv".into(), k.into()]);
    out
}
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN fails the test, as in JS
pub fn progressive_tiers(ctx: f64, ty: &str) -> String {
    if !(ctx >= 2048.0) {
        return String::new();
    }
    let fit = |most: f64, part: f64| most.min((ctx / part / 256.0).floor() * 256.0);
    let q4 = format!("q4_0:{}", js_num(fit(65536.0, 2.0)));
    match ty {
        "progressive83" | "progressive84" => format!("q8_0:{}", js_num(fit(2048.0, 4.0))),
        "progressive82" => format!("q8_0:{}", js_num(fit(8192.0, 4.0))),
        "progressive2" => q4,
        _ => format!("q8_0:{},{q4}", js_num(fit(8192.0, 4.0))),
    }
}
fn parallel_over_one(hand: &[String]) -> bool {
    hand.iter().any(|a| (a == "-np" || a == "--parallel") && {
        let i = hand.iter().position(|x| x == a).unwrap();
        num(hand.get(i + 1).map(|s| Value::String(s.clone())).as_ref()) > 1.0
    })
}
pub fn tiers_env(cfg: &Value, model: &str, ctx: f64, c: Caps, hand: &[String]) -> Env {
    let ty = mem_type_of(cfg, model, c);
    if !["progressive", "progressive2", "progressive83", "progressive84", "progressive82"].contains(&ty) || parallel_over_one(hand) {
        return Env::new();
    }
    let t = progressive_tiers(ctx, ty);
    if t.is_empty() {
        return Env::new();
    }
    Env::from([("LLAMA_KV_TIERS".into(), t), ("LLAMA_KV_TIERS_SLACK".into(), "4096".into())])
}
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN fails the test, as in JS
pub fn sink_env(cfg: &Value, model: &str, ctx: f64, c: Caps, hand: &[String]) -> Env {
    if !is_true(&cfg["turbo"]) || !is_true(&cfg["turboSink"]) || !c.sink || !(ctx > 512.0) {
        return Env::new();
    }
    if !TURBO_MEMS.contains(&mem_type_of(cfg, model, c)) || parallel_over_one(hand) {
        return Env::new();
    }
    Env::from([("LLAMA_KV_SINK".into(), "f16:128".into())])
}
pub fn turbo_standins(cfg: &Value) -> bool {
    is_true(&cfg["turbo"]) && is_true(&cfg["turboStandins"])
}
pub fn turbo_drive_standins(cfg: &Value) -> bool {
    is_true(&cfg["turbo"]) && is_true(&cfg["turboDriveStandins"]) && !turbo_standins(cfg)
}
pub const KEEP_GUESSES_FROM_BE: u64 = 46;
fn turbo_keep_guesses(cfg: &Value) -> bool {
    is_true(&cfg["turbo"]) && is_true(&cfg["turboKeepGuesses"])
}
const MODEL_GUESSERS: &[&str] = &["draft-mtp", "draft-dspark", "draft-simple", "draft-eagle3", "draft-dflash"];
pub fn keep_guesses_args(cfg: &Value, args: &[String], be: u64) -> Vec<String> {
    if !turbo_keep_guesses(cfg) || be < KEEP_GUESSES_FROM_BE || has(args, "--spec-draft-sampling") {
        return vec![];
    }
    let drafts = spec_types(args).iter().any(|t| MODEL_GUESSERS.contains(&t.as_str())) || has_any(args, DRAFT_BRAIN);
    if drafts {
        sv(&["--spec-draft-sampling", "probabilistic"])
    } else {
        vec![]
    }
}
pub fn keep_guesses_env(cfg: &Value, args: &[String], be: u64) -> Env {
    let on = turbo_keep_guesses(cfg) && be >= KEEP_GUESSES_FROM_BE && args.windows(2).any(|w| w[0] == "--spec-draft-sampling" && w[1] == "probabilistic");
    if on {
        Env::from([("LLAMA_SPEC_MB".into(), "1".into())])
    } else {
        Env::new()
    }
}
/// laptopThreads: `on_battery` is what the battery watch last saw.
pub fn laptop_threads(cfg: &Value, cpus: usize, on_battery: bool) -> Option<i64> {
    if !(is_true(&cfg["laptopMode"]) && on_battery) || pos_int(at(cfg, &["llamacpp", "threads"])).is_some() {
        return None;
    }
    Some(2.max((cpus.max(2) / 4) as i64))
}

// ---------- engine-tuning.js ----------

struct Field {
    k: &'static str,
    flags: &'static [&'static str],
    env: &'static str,
    min: f64,
    max: f64,
    int: bool,
    cpu_too: bool,
    path: bool,
    value: &'static str,
}
const fn fl(k: &'static str, flags: &'static [&'static str], min: f64, max: f64, int: bool) -> Field {
    Field { k, flags, env: "", min, max, int, cpu_too: false, path: false, value: "" }
}
const fn en(k: &'static str, env: &'static str, min: f64, max: f64, int: bool) -> Field {
    Field { k, flags: &[], env, min, max, int, cpu_too: false, path: false, value: "" }
}
const fn cpu(f: Field) -> Field {
    Field { cpu_too: true, ..f }
}
const FIELDS: &[Field] = &[
    fl("step", &["-b", "-ub"], 64.0, 16384.0, true),
    fl("cacheMB", &["--moe-cache-mib"], 256.0, 65536.0, true),
    fl("cpuShare", &["--moe-cache-cpu-share"], 0.0, 1.0, false),
    en("learn", "LLAMA_MOE_CACHE_LEARN", 1.0, 4096.0, true),
    en("learnMargin", "LLAMA_MOE_CACHE_LEARN_MARGIN", 1.0, 16.0, false),
    en("lookahead", "LLAMA_MOE_LOOKAHEAD", 1.0, 64.0, true),
    en("doorbell", "LLAMA_MOE_DOORBELL", 0.0, 1.0, true),
    en("cpuRead", "LLAMA_MOE_CACHE_CPU_READ", 33.0, 16384.0, true),
    en("lend", "LLAMA_MOE_CACHE_LEND", 33.0, 16384.0, true),
    en("draftGate", "LLAMA_SPEC_GATE", 0.01, 1.0, false),
    cpu(en("draftTimeGate", "LLAMA_SPEC_GATE_TIME", 0.0, 1.0, true)),
    cpu(en("pageWarm", "LLAMA_PAGE_WARM", 0.0, 1.0, true)),
    cpu(en("powerThrottle", "LLAMA_POWER_THROTTLING_OFF", 0.0, 1.0, true)),
    en("borrow", "LLAMA_MOE_CACHE_BORROW", 0.0, 1.0, true),
    en("shelf", "LLAMA_MOE_CACHE_TAIL", 0.0, 1.0, true),
    en("drive", "LLAMA_MOE_DRIVE", 0.0, 1.0, true),
    en("ramCache", "LLAMA_MOE_RAM_CACHE_MIB", 0.0, 262144.0, true),
    en("cacheFill", "LLAMA_MOE_CACHE_FILL", 0.0, 1.0, true),
    en("readInPlace", "LLAMA_MOE_CACHE_READ_IN_PLACE", 0.0, 1.0, true),
    en("readAhead", "LLAMA_MOE_CACHE_READ_AHEAD", 0.0, 1.0, true),
    en("borrowAllGroups", "LLAMA_MOE_CACHE_BORROW_ALL_GROUPS", 0.0, 1.0, true),
    en("registerRam", "LLAMA_MOE_REGISTER_RAM", 0.0, 1.0, true),
    en("wddmBudget", "GGML_CUDA_WDDM_BUDGET", 0.0, 1.0, true),
    Field { value: "drive", ..en("driveStandin", "LLAMA_MOE_STANDIN", 0.0, 1.0, true) },
    en("ramFloor", "LLAMA_MOE_RAM_FLOOR_MIB", 0.0, 65536.0, true),
    Field { path: true, ..en("hotSave", "LLAMA_MOE_CACHE_SAVE", 0.0, 1.0, true) },
];
const TUNE_MODES: &[&str] = &["bob", "hand", "conductor"];

fn clean_levers(v: &Value) -> BTreeMap<&'static str, f64> {
    let mut out = BTreeMap::new();
    let Some(o) = v.as_object() else { return out };
    for (k, raw) in o {
        let Some(f) = FIELDS.iter().find(|f| f.k == k) else { continue };
        if raw.is_null() || raw == "" || raw.is_boolean() {
            continue;
        }
        let n = num(Some(raw));
        if !n.is_finite() || n < f.min || n > f.max || (f.int && n.fract() != 0.0) {
            continue;
        }
        out.insert(f.k, n);
    }
    out
}
/// cleanTuning: (mode, levers per brain).
pub fn clean_tuning(t: &Value) -> (String, BTreeMap<String, BTreeMap<&'static str, f64>>) {
    let mode = t["mode"].as_str().filter(|m| TUNE_MODES.contains(m)).unwrap_or("conductor").to_string();
    let mut brains = BTreeMap::new();
    let mut add = |m: &Value, v: &Value| {
        let Some(m) = m.as_str().filter(|m| !m.is_empty() && m.chars().count() <= 300) else { return };
        let l = clean_levers(v);
        if !l.is_empty() {
            brains.insert(m.to_string(), l);
        }
    };
    if let Some(list) = t["list"].as_array() {
        for row in list.iter().take(200) {
            add(&row["model"], row);
        }
    }
    if let Some(b) = t["brains"].as_object() {
        for (m, v) in b {
            add(&Value::String(m.clone()), v);
        }
    }
    (mode, brains)
}
fn typed(args: &[String], flag: &str) -> bool {
    match flag {
        "-b" => has_any(args, &["-b", "--batch-size"]),
        "-ub" => has_any(args, &["-ub", "--ubatch-size"]),
        f => has(args, f),
    }
}
fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_' || c == '-' {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let t: String = out.trim_matches('-').chars().take(80).collect();
    if t.is_empty() {
        "brain".into()
    } else {
        t
    }
}
pub const RANKING_ENV: &str = "LLAMA_MOE_CACHE_RANKING";
/// hot-experts.js rankingFile.
pub fn ranking_file(cfg: &Value, model: &str, kind: &str) -> PathBuf {
    data_dir(cfg).join("hot-experts").join(format!("{}-{kind}.ranking", slug(model)))
}
pub struct Tuned {
    pub args: Vec<String>,
    pub env: Env,
    pub taken: Vec<String>,
}
/// tuningArgs: the levers set by hand for one brain (Engine tuning, "I'll set them myself").
pub fn tuning_args(cfg: &Value, model: &str, hand: &[String], cpu: bool) -> Tuned {
    let mut t = Tuned { args: vec![], env: Env::new(), taken: vec![] };
    if at(cfg, &["engineTuning", "mode"]) != "hand" || model.is_empty() {
        return t;
    }
    let (_, brains) = clean_tuning(&cfg["engineTuning"]);
    let Some(l) = brains.get(model) else { return t };
    for f in FIELDS {
        let Some(&n) = l.get(f.k) else { continue };
        let v = js_num(n);
        if !f.flags.is_empty() {
            if cpu && f.k != "step" {
                continue;
            }
            if f.k == "cpuShare" && !l.contains_key("cacheMB") {
                continue;
            }
            if f.flags.iter().any(|fl| typed(hand, fl)) {
                continue;
            }
            for fl in f.flags {
                t.args.extend([fl.to_string(), v.clone()]);
                t.taken.push(fl.to_string());
            }
        } else {
            if cpu && !f.cpu_too {
                continue;
            }
            if f.path {
                if n != 1.0 {
                    continue;
                }
                let file = ranking_file(cfg, model, "saved");
                t.env.insert(f.env.into(), file.to_string_lossy().into_owned());
                if file.exists() {
                    t.env.insert(RANKING_ENV.into(), file.to_string_lossy().into_owned());
                }
            } else if !f.value.is_empty() {
                if n == 1.0 {
                    t.env.insert(f.env.into(), f.value.into());
                }
            } else {
                t.env.insert(f.env.into(), v);
            }
        }
    }
    if has(&t.args, "--moe-cache-mib") && !has(&t.args, "--moe-cache-cpu-share") && !typed(hand, "--moe-cache-cpu-share") {
        t.args.extend(sv(&["--moe-cache-cpu-share", "0"]));
        t.taken.push("--moe-cache-cpu-share".into());
    }
    if has(&t.args, "--moe-cache-mib") && !has_any(hand, &["-lv", "--verbosity", "--log-verbosity"]) {
        t.args.extend(sv(&["-lv", "4"]));
    }
    t
}
pub fn doorbell_env(env: &Env) -> Env {
    let on = env.get("LLAMA_MOE_DOORBELL").is_some_and(|v| !v.is_empty() && super::js::str_num(v) != 0.0);
    let mut out = Env::new();
    if on {
        for (k, v) in [("CUDA_MODULE_LOADING", "EAGER"), ("LLAMA_MOE_DOORBELL_TIMEOUT_MS", "1500")] {
            if !env_set(env, k) {
                out.insert(k.into(), v.into());
            }
        }
    }
    out
}
pub fn register_ram_env(env: &Env, platform: &str, args: &[String], cpu: bool) -> Env {
    if platform != "linux" || cpu || env_set(env, "LLAMA_MOE_REGISTER_RAM") || !has_any(args, &["--n-cpu-moe", "--cpu-moe", "--moe-cache-mib", "-ot", "--override-tensor"]) {
        return Env::new();
    }
    Env::from([("LLAMA_MOE_REGISTER_RAM".into(), "1".into())])
}

// ---------- conductor.js ----------

pub const CHAT_STEP: u64 = 2048;
pub const COND_CACHE_MIB: u64 = 4096;
pub const FILL_FROM_BE: u64 = 39;
pub const FILL_STEP_FROM_BE: u64 = 42;
pub const APU_MAX_STEP: u64 = 2048;
/// The conductor's memory ladder (memory_ladder.rs): off unless engineTuning.memoryLadder is true, as everything new.
pub fn memory_ladder_on(cfg: &Value) -> bool {
    conductor_on(cfg) && at(cfg, &["engineTuning", "memoryLadder"]) == &Value::Bool(true)
}
pub fn conductor_picked(cfg: &Value) -> bool {
    at(cfg, &["engineTuning", "mode"]) == "conductor"
}
pub fn conductor_on(cfg: &Value) -> bool {
    at(cfg, &["engineTuning", "mode"]).as_str().filter(|m| TUNE_MODES.contains(m)).unwrap_or("conductor") == "conductor"
}
/// The last release whose own memory plan reads part 1 of a split model only (Lamplight's PR 254 reads them all): a
/// model with its weights in the later parts is placed by the launcher up to here.
pub const GUPPI_PART1_TO_BE: u64 = 56;
/// From this release Lamplight picks every setting that isn't passed (chat size, memory type, step, placement, MTP, the
/// guess limit, prompt reuse), and a passed one switches its own pick off. So from here the launcher passes only what a
/// person chose. The number is Lamplight's plan (handoffs 178), not a release yet; the running server confirms it with
/// "guppi": true in GET /props (server.rs).
pub const PLANS_ALL_FROM_BE: u64 = 60;
/// Set to 1, a flag given to such an engine is kept and it picks only the rest.
pub const HAND_KEY: &str = "LLAMA_GUPPI_HAND";
/// Lamplight plans its own memory and reading steps from this release on (GUPPI in the engine, on by default).
pub const GUPPI_FROM_BE: u64 = 51;
/// The launcher's own Conductor is the default from Lamplight 43 until the engine does the job itself: its expert
/// cache and step settings would only compete with GUPPI's.
pub fn conductor_default_fits(be: u64) -> bool {
    (43..GUPPI_FROM_BE).contains(&be)
}
/// Models whose MTP head isn't used unless asked for: NemoChonk wrote slower with it in every run with experts in RAM
/// (Lamplight's tests, Dec 23).
pub fn mtp_slower(info: Option<&gguf::Info>) -> bool {
    info.is_some_and(|i| i.arch.eq_ignore_ascii_case("nemochonk"))
}
pub fn cond_cache_wanted(experts: u64, file_bytes: f64, card_bytes: f64) -> bool {
    experts > 0 && card_bytes > 0.0 && file_bytes > card_bytes * 0.9
}
pub fn read_step_for(total: u64) -> u64 {
    if total >= 131072 {
        6144
    } else {
        4096
    }
}
/// GUPPI's measured speeds for a brain: tokens a second by step.
#[derive(Debug, Clone, Default)]
pub struct Speeds {
    pub read: BTreeMap<u64, f64>,
    pub write: BTreeMap<u64, f64>,
}
pub fn load_step_by_speed(speeds: Option<&Speeds>, chat: u64, max: u64, read_tok: f64) -> u64 {
    if max <= chat {
        return if max > 0 { max } else { chat };
    }
    let Some(sp) = speeds else { return max };
    let measured = |s: u64| sp.read.get(&s).is_some_and(|v| *v > 0.0) && sp.write.get(&s).is_some_and(|v| *v > 0.0);
    if !measured(max) {
        return max;
    }
    let n = 4096f64.max(if read_tok.is_nan() { 0.0 } else { read_tok });
    let o = 300.0;
    let time = |s: u64| n / sp.read[&s] + o / sp.write[&s];
    let mut best = max;
    let mut steps: Vec<u64> = vec![6144, 4096, chat];
    steps.dedup();
    let mut steps: Vec<u64> = steps.into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().filter(|x| *x < max && *x >= chat).collect();
    steps.sort_by(|a, b| b.cmp(a));
    for s in steps {
        if measured(s) && time(s) < time(best) * 0.95 {
            best = s;
        }
    }
    best
}
pub fn fill_env(cache_mib: u64, be: u64, env: &Env, step: u64) -> Env {
    if cache_mib == 0 || be < FILL_FROM_BE || env_set(env, "LLAMA_MOE_CACHE_FILL") {
        return Env::new();
    }
    let borrow = env.get("LLAMA_MOE_CACHE_BORROW").is_some_and(|v| !v.is_empty() && super::js::str_num(v) != 0.0);
    if borrow && be < FILL_STEP_FROM_BE {
        return Env::new();
    }
    let mut out = Env::from([("LLAMA_MOE_CACHE_FILL".to_string(), "1".to_string())]);
    if step > 0 && be >= FILL_STEP_FROM_BE {
        out.insert("LLAMA_MOE_CACHE_FILL_STEP".into(), step.to_string());
    }
    out
}
/// The Conductor's guess dial (engineTuning.guessDial, off by default): when the brain guesses ahead (its own
/// head or a drafter), Lamplight 0224 (`LLAMA_SPEC_WIDTH=auto`) picks each round's guess count from how often
/// the last guesses held, so the count rises with confidence and falls when guesses miss. `--draft-max` stays
/// the ceiling. A hand-set LLAMA_SPEC_WIDTH wins. Gain unproven in our lab, as we have yet to test (flat on the 27B so far).
pub fn guess_dial_env(cfg: &Value, env: &Env, guessing: bool) -> Env {
    if !guessing || !conductor_on(cfg) || !is_true(at(cfg, &["engineTuning", "guessDial"])) || env_set(env, "LLAMA_SPEC_WIDTH") {
        return Env::new();
    }
    Env::from([("LLAMA_SPEC_WIDTH".into(), "auto".into())])
}
pub fn mtp_spare_env(env: &Env, step: u64) -> Env {
    if env.get("LLAMA_MOE_CACHE_FILL").map(String::as_str) != Some("1") || env_set(env, "LLAMA_MOE_CACHE_FILL_SPARE_MIB") {
        return Env::new();
    }
    let v = 512 + (step.max(512) as f64 * 0.4375).ceil() as u64;
    Env::from([("LLAMA_MOE_CACHE_FILL_SPARE_MIB".into(), v.to_string())])
}
pub fn reader_spare_env(env: &Env, hand: &Env, reader_bytes: u64) -> Env {
    if env.get("LLAMA_MOE_CACHE_FILL").map(String::as_str) != Some("1") || reader_bytes == 0 || env_set(hand, "LLAMA_MOE_CACHE_FILL_SPARE_MIB") {
        return Env::new();
    }
    let have = env.get("LLAMA_MOE_CACHE_FILL_SPARE_MIB").map(|v| super::js::str_num(v)).filter(|n| *n > 0.0).unwrap_or(512.0);
    let v = have + (reader_bytes as f64 / 1048576.0).ceil() + 512.0;
    Env::from([("LLAMA_MOE_CACHE_FILL_SPARE_MIB".into(), js_num(v))])
}
pub fn load_at_step(args: &[String], step: u64) -> Vec<String> {
    let mut a = args.to_vec();
    let mut set = |flag: &str, at_least: bool| match a.iter().rposition(|x| x == flag) {
        Some(i) if i + 1 < a.len() => {
            let old = num(Some(&Value::String(a[i + 1].clone())));
            let old = if old.is_nan() { 0.0 } else { old };
            a[i + 1] = if at_least { js_num(old.max(step as f64)) } else { step.to_string() };
        }
        Some(_) => a.push(step.to_string()),
        None => a.extend([flag.to_string(), step.to_string()]),
    };
    set("-ub", false);
    set("-b", true);
    a
}

// ---------- step-fit.js ----------

pub fn step_fit_on(cfg: &Value) -> bool {
    is_true(&cfg["smallStepFit"])
}
pub fn with_step(args: &[String], ub: u64) -> Vec<String> {
    let mut out = vec![];
    let mut i = 0;
    while i < args.len() {
        if args[i] == "-ub" || args[i] == "--ubatch-size" {
            i += 2;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    if let Some(bi) = out.iter().position(|a| a == "-b" || a == "--batch-size") {
        if bi + 1 < out.len() && num(Some(&Value::String(out[bi + 1].clone()))) < ub as f64 {
            out[bi + 1] = ub.to_string();
        }
    }
    out.extend(["-ub".into(), ub.to_string()]);
    out
}
pub fn copy_per_pass_env(cfg: &Value, be: u64) -> Env {
    if step_fit_on(cfg) && be >= 47 {
        Env::from([("GGML_SCHED_WEIGHT_COPY_PER_SPLIT".into(), "1".into())])
    } else {
        Env::new()
    }
}

// ---------- tuning.js, chat-places.js, brain-place.js, model-ctx.js, self-work.js ----------

pub fn data_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["dataDir"].as_str().unwrap_or(""))
}
pub fn card_gb(cfg: &Value) -> f64 {
    let a = num(cfg.get("gpuVramGB"));
    if a.is_finite() && a != 0.0 {
        return a;
    }
    let b = num(cfg.get("cardGB"));
    if b.is_finite() {
        b
    } else {
        0.0
    }
}
pub fn start_dir(cfg: &Value) -> PathBuf {
    data_dir(cfg).join("chat-start")
}
pub fn places_dir(cfg: &Value) -> PathBuf {
    data_dir(cfg).join("chat-places")
}
pub fn chat_places_on(cfg: &Value) -> bool {
    cfg["chatPlaces"] != Value::Bool(false)
}
/// cpuPlan (Games first): (threads, cpu range) or None.
pub fn cpu_plan(cfg: &Value, cpus: usize, cpu_model: &str) -> Option<(i64, Option<String>)> {
    if !is_true(&cfg["gamesFirst"]) {
        return None;
    }
    let logical = cpus.max(1);
    let m = cpu_model.to_lowercase();
    let pairs = (m.contains("amd") || m.contains("intel")) && logical.is_multiple_of(2) && logical >= 4;
    let cores = if pairs { logical / 2 } else { logical } as i64;
    let set = pos_int(at(cfg, &["llamacpp", "threads"]));
    let ryzen9 = m.match_indices("ryzen 9").any(|(i, s)| m[i + s.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_')));
    if ryzen9 && logical >= 24 {
        return Some((set.unwrap_or(cores / 2), Some(format!("{}-{}", logical / 2, logical - 1))));
    }
    Some((set.unwrap_or((cores - 2).max(2)), None))
}
pub fn ram_cache_mib(free: f64, brain_ram: f64, keep: f64) -> u64 {
    let room = (if free.is_nan() { 0.0 } else { free }) - brain_ram.max(0.0) - keep.max(0.0);
    ((room / 2.0 / 1048576.0).floor()).clamp(0.0, 8192.0) as u64
}
pub fn place_args(cfg: &Value, model: &str, cpu: bool, layers: u64) -> Vec<String> {
    let p = at(cfg, &["brainPlace", model]);
    let Some(n) = int(&p["cpuMoe"]) else { return vec![] };
    if cpu || !p.is_object() || p["mode"] != "hand" {
        return vec![];
    }
    let v = if layers > 0 { n.min(layers as i64) } else { n };
    vec!["--n-cpu-moe".into(), v.to_string()]
}
pub fn stretch_on(cfg: &Value) -> bool {
    is_true(&cfg["brainCtxStretch"])
}
pub fn self_work_on(cfg: &Value) -> bool {
    is_true(at(cfg, &["selfWork", "enabled"]))
}
/// (native, most) for a brain that can be stretched.
pub fn stretch_plan(i: &gguf::Info) -> Option<(u64, u64)> {
    let arch = i.arch.to_lowercase();
    if arch.starts_with("qwen35") {
        return (i.ctx_train == Some(262144)).then_some((262144, 1048576));
    }
    // Qwen 4 is trained for 1M, so the family's stretch of 4 reaches 4M. Not in Qwen's card, and unproven in our lab, as
    // we have yet to test; only past 1M, and only when picked.
    if arch.starts_with("qwen4") {
        return (i.ctx_train == Some(1048576)).then_some((1048576, 4194304));
    }
    if arch == "qwen3" || arch == "qwen3moe" {
        if i.ctx_train == Some(262144) && i.name.to_lowercase().contains("coder") {
            return Some((262144, 1048576));
        }
        if matches!(i.ctx_train, Some(32768) | Some(40960)) {
            return Some((32768, 131072));
        }
    }
    None
}
pub fn yarn_args(ctx: u64, native: u64) -> Vec<String> {
    if native == 0 || ctx <= native {
        return vec![];
    }
    let factor = 4f64.min(ctx as f64 / native as f64);
    vec!["--rope-scaling".into(), "yarn".into(), "--rope-scale".into(), js_num((factor * 100.0).round() / 100.0), "--yarn-orig-ctx".into(), native.to_string()]
}

// ---------- model-family.js ----------

pub fn family_of(model: &str, info: Option<&gguf::Info>) -> Option<&'static str> {
    let arch = info.map(|i| i.arch.to_lowercase()).unwrap_or_default();
    let hay = format!("{arch} {} {model}", info.map(|i| i.name.as_str()).unwrap_or("")).to_lowercase();
    let re = |p: &str| crate::engine::extras::re_like(&hay, p);
    if arch.starts_with("gemma4") || re("gemma[-_ ]?4") {
        return Some("gemma4");
    }
    if re("gpt[-_ ]?oss") {
        return Some("gpt-oss");
    }
    if re("qwen[-_ ]?3[-_ ]?coder") || re("qwen3moe.*coder") || re("coder.*qwen3") || (arch.starts_with("qwen3") && hay.contains("coder")) {
        return Some("qwen3-coder");
    }
    // Dec 4 2026: Qwen 4, by name only (its file kind qwen4exp is Flash-Next's too).
    let named = format!("{} {model}", info.map(|i| i.name.as_str()).unwrap_or("")).to_lowercase();
    if is_qwen4(&named) {
        return Some("qwen4");
    }
    let a35 = ["qwen35", "qwen36", "qwen37", "qwen38", "qwen39", "qwen3next"].iter().any(|p| arch.starts_with(p));
    if a35 || re("qwen[-_ ]?3\\.[5-9]") {
        return Some("qwen3.5");
    }
    if arch == "qwen3" || arch == "qwen3moe" || re("qwen[-_ ]?3\\b") || re("qwen3[-_:]") {
        return Some("qwen3");
    }
    if arch == "qwen2" || re("qwen[-_ ]?2\\.5") {
        return Some("qwen2.5");
    }
    None
}

/// "qwen4" (or "qwen 4", "qwen-4") not followed by a digit, a dot or "exp".
pub fn is_qwen4(hay: &str) -> bool {
    let h = hay.as_bytes();
    (0..h.len()).any(|i| {
        if !hay[i..].starts_with("qwen") {
            return false;
        }
        let mut j = i + 4;
        if matches!(h.get(j), Some(b'-' | b'_' | b' ')) {
            j += 1;
        }
        h.get(j) == Some(&b'4') && !matches!(h.get(j + 1), Some(b'0'..=b'9' | b'.')) && !hay[j + 1..].starts_with("exp")
    })
}
/// A tiny matcher for the fixed patterns family_of uses: literals, `[-_ ]?`, `[-_:]`, `[5-9]`, `\.`, `\b` and `.*`.
#[doc(hidden)]
pub fn re_like(hay: &str, pat: &str) -> bool {
    #[derive(Clone)]
    enum T {
        Lit(char),
        Set(Vec<char>, bool),
        Range(char, char),
        Word,
        Any,
    }
    let mut toks = vec![];
    let p: Vec<char> = pat.chars().collect();
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '\\' => {
                i += 1;
                toks.push(if p[i] == 'b' { T::Word } else { T::Lit(p[i]) });
            }
            '[' => {
                let end = p[i..].iter().position(|c| *c == ']').unwrap() + i;
                let body: Vec<char> = p[i + 1..end].to_vec();
                i = end;
                let opt = p.get(i + 1) == Some(&'?');
                if opt {
                    i += 1;
                }
                if body.len() == 3 && body[1] == '-' {
                    toks.push(T::Range(body[0], body[2]));
                } else {
                    toks.push(T::Set(body, opt));
                }
            }
            '.' if p.get(i + 1) == Some(&'*') => {
                toks.push(T::Any);
                i += 1;
            }
            c => toks.push(T::Lit(c)),
        }
        i += 1;
    }
    let h: Vec<char> = hay.chars().collect();
    fn word(c: Option<&char>) -> bool {
        c.is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    }
    fn go(t: &[T], h: &[char], at: usize) -> bool {
        let Some(first) = t.first() else { return true };
        match first {
            T::Lit(c) => h.get(at) == Some(c) && go(&t[1..], h, at + 1),
            T::Range(a, b) => h.get(at).is_some_and(|c| c >= a && c <= b) && go(&t[1..], h, at + 1),
            T::Set(s, opt) => (h.get(at).is_some_and(|c| s.contains(c)) && go(&t[1..], h, at + 1)) || (*opt && go(&t[1..], h, at)),
            T::Word => (word(if at == 0 { None } else { h.get(at - 1) }) != word(h.get(at))) && go(&t[1..], h, at),
            T::Any => (at..=h.len()).any(|k| go(&t[1..], h, k)),
        }
    }
    (0..=h.len()).any(|s| go(&toks, &h, s))
}

/// templateFor: the --chat-template-file to pass, or None to let the file's own template stand.
pub fn template_for(lc: &Value, model: &str, gguf_file: &Path, force: bool, template_dir: &Path) -> Option<PathBuf> {
    match at(lc, &["templates", model]) {
        Value::String(s) if s == "own" => return None,
        Value::String(s) if !s.is_empty() => return Some(PathBuf::from(s)),
        _ => {}
    }
    let info = gguf::info(gguf_file)?;
    if (!info.template.is_empty() || !info.tool_template.is_empty()) && !force {
        return None;
    }
    let fam = family_of(model, Some(&info))?;
    let small = re_like(&format!("{model} {}", info.name).to_lowercase(), "\\be[24]b\\b");
    let file = match fam {
        "gemma4" if small => "gemma4-small.jinja",
        "gemma4" => "gemma4.jinja",
        "gpt-oss" => "gpt-oss.jinja",
        "qwen3" => "qwen3.jinja",
        "qwen3-coder" => "qwen3-coder.jinja",
        "qwen3.5" => "qwen3.5.jinja",
        "qwen4" => return None, // no template of ours: its file's own stands
        _ => "qwen2.5.jinja",
    };
    let full = template_dir.join(file);
    full.exists().then_some(full)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_launchers_conductor_leaves_the_dials_to_guppi() {
        assert_eq!([42, 43, 50, 51, 55].map(conductor_default_fits), [false, true, true, false, false]);
        let i = |arch: &str| gguf::Info { arch: arch.into(), ..Default::default() };
        assert!(mtp_slower(Some(&i("nemochonk"))) && !mtp_slower(Some(&i("qwen4exp"))) && !mtp_slower(None));
    }

    #[test]
    fn qwen_4_stretches_past_a_million_only_when_trained_for_it() {
        let i = |arch: &str, ctx: u64| gguf::Info { arch: arch.into(), ctx_train: Some(ctx), ..Default::default() };
        assert_eq!(stretch_plan(&i("qwen4moe", 1048576)), Some((1048576, 4194304)));
        assert_eq!(stretch_plan(&i("qwen4", 262144)), None);
        assert_eq!(yarn_args(1048576, 1048576), Vec::<String>::new());
        assert_eq!(yarn_args(2097152, 1048576)[3], "2");
        assert_eq!(yarn_args(4194304, 1048576)[3], "4");
    }

    #[test]
    fn the_guess_dial_is_off_by_default_and_only_turns_on_with_the_conductor_and_a_guesser() {
        let none = Env::new();
        let on = json!({ "engineTuning": { "mode": "conductor", "guessDial": true } });
        assert!(guess_dial_env(&json!({}), &none, true).is_empty());
        assert!(guess_dial_env(&json!({ "engineTuning": { "mode": "hand", "guessDial": true } }), &none, true).is_empty());
        assert!(guess_dial_env(&on, &none, false).is_empty());
        assert_eq!(guess_dial_env(&on, &none, true).get("LLAMA_SPEC_WIDTH").map(String::as_str), Some("auto"));
        let hand = Env::from([("LLAMA_SPEC_WIDTH".to_string(), "4".to_string())]);
        assert!(guess_dial_env(&on, &hand, true).is_empty());
    }

    #[test]
    fn qwen4_family_and_table_brains() {
        assert_eq!(family_of("qwen4-35b-a3b", None), Some("qwen4"));
        assert_eq!(family_of("Qwen4-35B-A3B-Heretic", None), Some("qwen4"));
        let fnx = gguf::Info { arch: "qwen4exp".into(), name: "Qwen3.8 Flash Next".into(), ..Default::default() };
        assert_eq!(family_of("x", Some(&fnx)), Some("qwen3.5"));
        assert!(has_lookup_table(Some(&fnx)));
        assert!(!is_qwen4("qwen4exp") && !is_qwen4("qwen45") && is_qwen4("qwen 4 35b"));
        assert_eq!(table_guesses(&sv(&["--fit", "on"])), 1);
        assert_eq!(table_guesses(&sv(&["-ngl", "999"])), 2);
    }

    #[test]
    fn families_and_the_little_matcher() {
        assert!(re_like("qwen3:4b", "qwen3[-_:]"));
        assert!(re_like("x qwen 3.6", "qwen[-_ ]?3\\.[5-9]"));
        assert!(!re_like("qwen3x", "qwen[-_ ]?3\\b"));
        assert!(re_like("gemma4:e4b", "\\be[24]b\\b"));
        assert_eq!(family_of("qwen3-4b", None), Some("qwen3"));
        assert_eq!(family_of("gpt-oss:20b", None), Some("gpt-oss"));
        assert_eq!(family_of("llama3", None), None);
    }

    #[test]
    fn memory_types_follow_the_engine() {
        let cfg = json!({ "brainMemType": { "a": "smallest", "b": "progressive" } });
        assert_eq!(mem_type_of(&cfg, "a", Caps::default()), "small");
        assert_eq!(mem_type_of(&cfg, "a", Caps { q3: true, ..Default::default() }), "smallest");
        assert_eq!(mem_type_of(&cfg, "b", Caps { q3: true, tiers: true, ..Default::default() }), "progressive");
        let hand = sv(&["-fa", "on", "-ctk", "q8_0", "-ctv", "q8_0"]);
        assert_eq!(mem_args(&cfg, "a", Some(&hand), Caps::default()), sv(&["-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0"]));
        assert_eq!(progressive_tiers(32768.0, "progressive"), "q8_0:8192,q4_0:16384");
        assert_eq!(progressive_tiers(65536.0, "progressive82"), "q8_0:8192");
    }

    #[test]
    fn steps_and_spares() {
        assert_eq!(load_at_step(&sv(&["-b", "512", "-ub", "1024"]), 4096), sv(&["-b", "4096", "-ub", "4096"]));
        assert_eq!(with_step(&sv(&["-b", "256", "-ub", "4096"]), 512), sv(&["-b", "512", "-ub", "512"]));
        let fill = fill_env(4096, 47, &Env::new(), 4096);
        assert_eq!(fill.get("LLAMA_MOE_CACHE_FILL_STEP").map(String::as_str), Some("4096"));
        assert_eq!(mtp_spare_env(&fill, 4096)["LLAMA_MOE_CACHE_FILL_SPARE_MIB"], "2304");
        assert_eq!(draft_num_args(9000, Some(16), Some(1)), sv(&["--draft-max", "16", "--draft-min", "1"]));
        assert_eq!(yarn_args(524288, 262144), sv(&["--rope-scaling", "yarn", "--rope-scale", "2", "--yarn-orig-ctx", "262144"]));
    }

    #[test]
    fn split_file_names() {
        assert_eq!(stem("Brain-00001-of-00003.gguf"), "brain");
        assert!(later_part("mtp-Brain-00002-of-00003.gguf"));
        assert!(!later_part("mtp-Brain-00001-of-00003.gguf"));
        assert_eq!(mtp_mark("Brain-MTP-Q4.gguf"), Some((5, 10)));
        assert_eq!(mtp_mark("mtp-brain.gguf"), Some((0, 4)));
    }
}
