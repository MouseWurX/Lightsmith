// GUPPI fits his working memory to the card (Bob's src/step-fit.js and its part of llamacpp.js; setting smallStepFit).
// A brain whose working memory (the engine's compute buffer, which grows with the reading step -ub) doesn't fit the
// card gets a smaller step, remembered per brain, chat memory asked for and engine build (Node's engine-care file,
// key stepFit, so a step Bob found carries over). After a load, the engine's own lines say what it put on each card;
// when they add up to more than the card had and the working memory is what crowds it, the step is cut to the biggest
// power of two that fits. Only when the step is at its floor does the chat memory halve. A load that ran out of card
// memory loads once more at the smaller step; a brain that loaded short anyway switches in place where Lamplight can
// (POST /context), else the next load opens at it.
//
// Not ported: reading the fit's plan while the engine starts and stopping that start before the weights load
// (fitPlanEarly). Here the brain loads, the step is found from its lines, and the switch happens in place.

use super::extras::data_dir;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const STEP_FIT_MARGIN_MIB: f64 = 512.0;
pub const STEP_FIT_MIN_UB: u64 = 64;
pub const STEP_FIT_MIN_CTX: u64 = 16384;
pub const STEP_FIT_BIG_MIB: f64 = 1024.0;
pub const DEFAULT_UB: u64 = 512;

/// One card's use after a load, in MiB.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardUse {
    pub free: Option<f64>,
    pub model: f64,
    pub kv: f64,
    pub compute: f64,
}

fn re(cell: &'static OnceLock<regex::Regex>, pat: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(pat).unwrap())
}

const DEV: &str = r"((?:CUDA|ROCm|HIP|Vulkan|SYCL)\d+)";

/// cardUse: what the engine said about each graphics card. A load said again later (the fit tries several placements
/// first) counts only from the last "using device" line on.
pub fn card_use(log: &str) -> BTreeMap<String, CardUse> {
    static FREE: OnceLock<regex::Regex> = OnceLock::new();
    static MODEL: OnceLock<regex::Regex> = OnceLock::new();
    static KV: OnceLock<regex::Regex> = OnceLock::new();
    static COMPUTE: OnceLock<regex::Regex> = OnceLock::new();
    static OOM: OnceLock<regex::Regex> = OnceLock::new();
    let text = log.replace("\r\n", "\n");
    let mut free_at: BTreeMap<String, f64> = BTreeMap::new();
    for c in re(&FREE, &format!(r"using device {DEV} \(.*?\) - (\d+) MiB free")).captures_iter(&text) {
        free_at.insert(c[1].to_string(), c[2].parse().unwrap_or(0.0));
    }
    let mut text = text.as_str();
    if let Some(last) = text.rfind("using device ").filter(|i| *i > 0) {
        let start = text[..last].rfind('\n').map(|i| i + 1).unwrap_or(0);
        text = &text[start..];
    }
    let sum = |r: &regex::Regex| {
        let mut out: BTreeMap<String, f64> = BTreeMap::new();
        for c in r.captures_iter(text) {
            *out.entry(c[1].to_string()).or_default() += c[2].parse::<f64>().unwrap_or(0.0);
        }
        out
    };
    let model = sum(re(&MODEL, &format!(r"{DEV} model buffer size\s*=\s*([\d.]+) MiB")));
    let kv = sum(re(&KV, &format!(r"{DEV} (?:KV|RS) buffer size\s*=\s*([\d.]+) MiB")));
    let mut compute = sum(re(&COMPUTE, &format!(r"{DEV} compute buffer size\s*=\s*([\d.]+) MiB")));
    for c in re(&OOM, r"allocating ([\d.]+) MiB on device (\d+): \w+ failed: out of memory").captures_iter(text) {
        let d = format!("CUDA{}", &c[2]);
        let v: f64 = c[1].parse().unwrap_or(0.0);
        let e = compute.entry(d).or_default();
        *e = e.max(v);
    }
    let mut out = BTreeMap::new();
    for d in free_at.keys().chain(compute.keys()) {
        out.insert(d.clone(), CardUse { free: free_at.get(d).copied(), model: *model.get(d).unwrap_or(&0.0), kv: *kv.get(d).unwrap_or(&0.0), compute: *compute.get(d).unwrap_or(&0.0) });
    }
    out
}

/// fitDeficitMiB: the fit's own word when moving every expert to RAM still leaves the card short, less the part of the
/// fit's target over our margin.
pub fn fit_deficit_mib(log: &str) -> f64 {
    static DEF: OnceLock<regex::Regex> = OnceLock::new();
    static TARGET: OnceLock<regex::Regex> = OnceLock::new();
    let Some(last) = re(&DEF, r"still a total deficit of (\d+) MiB").captures_iter(log).last() else { return 0.0 };
    let target = re(&TARGET, r"free memory target of (\d+) MiB").captures_iter(log).last().map(|c| c[1].parse::<f64>().unwrap_or(0.0)).filter(|t| *t != 0.0).unwrap_or(STEP_FIT_MARGIN_MIB);
    (last[1].parse::<f64>().unwrap_or(0.0) - (target - STEP_FIT_MARGIN_MIB).max(0.0)).max(0.0)
}

/// ubOf: the reading step on a command line (llama-server's own 512 when none is given).
pub fn ub_of(args: &[String]) -> u64 {
    for i in (0..args.len().saturating_sub(1)).rev() {
        if args[i] == "-ub" || args[i] == "--ubatch-size" {
            return args[i + 1].parse::<f64>().ok().filter(|n| *n > 0.0).map(|n| n as u64).unwrap_or(DEFAULT_UB);
        }
    }
    DEFAULT_UB
}

/// The card that is shortest: (device, short MiB, working memory MiB).
pub fn shortest(log: &str) -> Option<(String, f64, f64)> {
    let mut best: Option<(String, f64, f64)> = None;
    for (dev, u) in card_use(log) {
        if u.compute <= 0.0 {
            continue;
        }
        let short = match u.free {
            Some(f) => u.model + u.kv + u.compute + STEP_FIT_MARGIN_MIB - f,
            None => 0.0,
        };
        if best.as_ref().is_none_or(|b| short > b.1) {
            best = Some((dev, short.round().max(0.0), u.compute));
        }
    }
    let deficit = fit_deficit_mib(log);
    if let Some(b) = best.as_mut() {
        if deficit > 0.0 && deficit > b.1 {
            b.1 = deficit;
        }
    }
    best
}

/// A smaller step (and maybe a smaller chat memory) for a brain.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub ub: u64,
    pub ctx: u64,
    pub per_ub_mib: f64,
    pub why: String,
}

/// planFrom: the step that would fit, or a halved chat memory when the step is at its floor; None when nothing should
/// change.
pub fn plan_from(dev: &str, compute: f64, short: f64, ub: u64, ctx: u64) -> Option<Plan> {
    if short <= 0.0 || compute < STEP_FIT_BIG_MIB {
        return None;
    }
    let want = compute - short;
    let per_ub_mib = ((compute / ub as f64) * 100.0).round() / 100.0;
    let mut next = ub;
    while next > STEP_FIT_MIN_UB && compute * (next as f64 / ub as f64) > want {
        next = STEP_FIT_MIN_UB.max(next / 2);
    }
    let said = format!("the working memory was {} MiB at step {ub} on {dev}, {} MiB more than the card had", compute.round() as i64, short.round() as i64);
    if next < ub && compute * (next as f64 / ub as f64) <= want {
        return Some(Plan { ub: next, ctx, per_ub_mib, why: said });
    }
    if ctx >= STEP_FIT_MIN_CTX * 2 {
        return Some(Plan { ub: next, ctx: ctx / 2, per_ub_mib, why: format!("{said}, even at step {next}") });
    }
    if next < ub {
        return Some(Plan { ub: next, ctx, per_ub_mib, why: format!("{said}; step {next} is the smallest I go") });
    }
    None
}

/// stepFitPlan: the plan from a load's lines.
pub fn step_fit_plan(log: &str, ub: u64, ctx: u64) -> Option<Plan> {
    let (dev, short, compute) = shortest(log)?;
    plan_from(&dev, compute, short, ub, ctx)
}

/// stepFitLine: the note for the chat page, once per brain.
pub fn step_fit_line(label: &str, ub: u64, ctx: u64, was_ctx: u64) -> String {
    let mem = if ctx > 0 && was_ctx > 0 && ctx < was_ctx { format!(", and a {}K chat memory", (ctx as f64 / 1024.0).round() as u64) } else { String::new() };
    format!("The {label}'s working memory didn't fit the graphics card at the usual reading step, so it reads in smaller steps now ({ub} tokens at a time{mem}). Long prompts read slower, but nothing spills into slow shared memory.")
}

/// Node's memoryFailure: the engine's words for running out of memory while loading.
pub fn memory_failure(out: &str) -> bool {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    re(&R, r"(?i)out of memory|cudaMalloc failed|failed to allocate|ErrorOutOfDeviceMemory|unable to allocate|alloc.*(buffer|memory).*fail|not enough memory").is_match(out)
}

// ------------------------------------------------------------------ remembered steps (engine-care<tag>.json, stepFit)

pub fn care_file(cfg: &Value, tag: &str) -> PathBuf {
    data_dir(cfg).join(format!("engine-care{tag}.json"))
}

/// The remembered steps: "<brain>|<chat memory asked>" -> { ub, ctx, perUbMiB?, be, at, why }.
pub fn load(cfg: &Value, tag: &str) -> BTreeMap<String, Value> {
    crate::home::read_json(&care_file(cfg, tag)).and_then(|v| v.get("stepFit").and_then(Value::as_object).cloned()).map(|m| m.into_iter().collect()).unwrap_or_default()
}

/// Saves the steps into the care file, keeping whatever else it holds.
pub fn save(cfg: &Value, tag: &str, steps: &BTreeMap<String, Value>) {
    let file = care_file(cfg, tag);
    let mut care = crate::home::read_json(&file).filter(Value::is_object).unwrap_or_else(|| json!({}));
    care["stepFit"] = Value::Object(steps.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&file, serde_json::to_string(&care).unwrap_or_default());
}

/// stepFitFor: the step this brain needed before at this chat memory (asked for, or with `exact` off, the one it
/// ended at), on this engine build.
pub fn step_for(steps: &BTreeMap<String, Value>, model: &str, ctx: u64, be: u64, exact: bool) -> Option<Value> {
    if ctx == 0 {
        return None;
    }
    let pre = format!("{model}|");
    steps.iter().find_map(|(k, r)| {
        let asked = k.strip_prefix(&pre)?.parse::<f64>().ok()?;
        let ub = r["ub"].as_f64().unwrap_or(0.0);
        if ub <= 0.0 || r["be"].as_u64() != Some(be) {
            return None;
        }
        (asked == ctx as f64 || (!exact && r["ctx"].as_f64() == Some(ctx as f64))).then(|| r.clone())
    })
}

/// The record stepFitSave keeps for a plan.
pub fn record(plan: &Plan, be: u64, now_iso: &str) -> Value {
    let mut r = json!({ "ub": plan.ub, "ctx": plan.ctx, "be": be, "at": now_iso, "why": plan.why.chars().take(160).collect::<String>() });
    if plan.per_ub_mib > 0.0 {
        r["perUbMiB"] = json!(plan.per_ub_mib);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: &str = "llama_model_load_from_file_impl: using device CUDA0 (NVIDIA GeForce RTX 3060 Laptop GPU) - 5170 MiB free\n\
load_tensors: CUDA0 model buffer size = 1800.00 MiB\n\
llama_kv_cache: CUDA0 KV buffer size = 640.00 MiB\n\
llama_context: CUDA0 compute buffer size = 4400.00 MiB\n\
llama_context: CUDA_Host compute buffer size = 80.00 MiB\n";

    #[test]
    fn the_cards_use_is_read_from_the_engines_lines() {
        let u = card_use(LAPTOP);
        assert_eq!(u.len(), 1, "CUDA_Host is not a card");
        assert_eq!(u["CUDA0"], CardUse { free: Some(5170.0), model: 1800.0, kv: 640.0, compute: 4400.0 });
        let (dev, short, compute) = shortest(LAPTOP).unwrap();
        assert_eq!((dev.as_str(), short, compute), ("CUDA0", 2182.0, 4400.0));
        let p = step_fit_plan(LAPTOP, 512, 32768).unwrap();
        assert_eq!(p.ub, 256);
        assert_eq!(p.ctx, 32768);
        assert_eq!(p.per_ub_mib, 8.59);
        assert_eq!(p.why, "the working memory was 4400 MiB at step 512 on CUDA0, 2182 MiB more than the card had");
    }

    #[test]
    fn a_step_at_its_floor_halves_the_chat_memory() {
        assert_eq!(plan_from("CUDA0", 4000.0, 3990.0, 64, 65536).unwrap().ctx, 32768);
        assert_eq!(plan_from("CUDA0", 4000.0, 3990.0, 64, 16384), None);
        assert!(plan_from("CUDA0", 4000.0, 3990.0, 512, 16384).unwrap().why.ends_with("step 64 is the smallest I go"));
        assert_eq!(plan_from("CUDA0", 900.0, 300.0, 512, 32768), None, "small working memory: the fit moves weights instead");
        assert_eq!(plan_from("CUDA0", 4000.0, 0.0, 512, 32768), None);
    }

    #[test]
    fn the_fits_deficit_counts_too() {
        let log = "using device CUDA0 (x) - 6000 MiB free\nCUDA0 compute buffer size = 3000.00 MiB\nfree memory target of 1024 MiB\nwith only dense weights in device memory there is still a total deficit of 3000 MiB\n";
        assert_eq!(fit_deficit_mib(log), 2488.0);
        assert_eq!(shortest(log).unwrap().1, 2488.0);
        let oom = "using device CUDA0 (x) - 6000 MiB free\nggml_backend_cuda_buffer_type_alloc_buffer: allocating 7400.00 MiB on device 0: cudaMalloc failed: out of memory\n";
        assert_eq!(card_use(oom)["CUDA0"].compute, 7400.0);
        assert!(memory_failure(oom));
        assert!(!memory_failure("model loaded"));
    }

    #[test]
    fn steps_are_remembered_per_brain_chat_memory_and_build() {
        let p = Plan { ub: 128, ctx: 16384, per_ub_mib: 8.5, why: "x".into() };
        let mut steps = BTreeMap::new();
        steps.insert("m|32768".to_string(), record(&p, 51, "2026-12-21 08:00"));
        assert_eq!(step_for(&steps, "m", 32768, 51, true).unwrap()["ub"], 128);
        assert_eq!(step_for(&steps, "m", 16384, 51, false).unwrap()["ub"], 128, "the chat memory it ended at");
        assert!(step_for(&steps, "m", 16384, 51, true).is_none());
        assert!(step_for(&steps, "m", 32768, 52, true).is_none(), "a newer engine may need less");
        assert!(step_for(&steps, "m2", 32768, 51, true).is_none());
        assert_eq!(ub_of(&["-ub".into(), "256".into()]), 256);
        assert_eq!(ub_of(&[]), 512);
        assert_eq!(step_fit_line("main model", 256, 16384, 32768), "The main model's working memory didn't fit the graphics card at the usual reading step, so it reads in smaller steps now (256 tokens at a time, and a 16K chat memory). Long prompts read slower, but nothing spills into slow shared memory.");
    }

    #[test]
    fn the_care_file_keeps_what_else_it_holds() {
        let d = std::env::temp_dir().join(format!("ls-stepfit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let cfg = json!({ "dataDir": d.to_string_lossy() });
        std::fs::write(care_file(&cfg, ""), r#"{"apuFit":{"m":1}}"#).unwrap();
        let mut steps = BTreeMap::new();
        steps.insert("m|32768".to_string(), json!({ "ub": 128, "be": 51 }));
        save(&cfg, "", &steps);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(care_file(&cfg, "")).unwrap()).unwrap();
        assert_eq!(v["apuFit"]["m"], 1);
        assert_eq!(load(&cfg, "")["m|32768"]["ub"], 128);
        let _ = std::fs::remove_dir_all(&d);
    }
}
