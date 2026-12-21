// Brains on built-in graphics (Bob's apu-fit.js and conductor.js apuStepOk; "built-in graphics", cfg.sharedGraphics,
// such as a Legion Go's Radeon 780M). Everything on the graphics there is ordinary RAM the driver holds on to, so a
// brain's need counts the file, its chat memory, the working buffers and the driver; it goes wholly on the graphics
// only when all of that fits with room to spare, else as many layers as fit, else the processor alone. A load that
// still runs out of memory steps down (half the graphics share, then the processor alone, then half the chat memory),
// remembered per brain (engine-care.json apuFit, as Bob keeps it).

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// "Memory kept for Windows" (apuHoldbackGB, 0 to 8 GB, 0.5 to start with); at least 1 GB is left free regardless.
pub const HOLDBACK_DEFAULT_GB: f64 = 0.5;
pub const KEEP_MIN_GB: f64 = 1.0;
/// The graphics driver's own share (Vulkan's pools and staging buffers).
pub const DRIVER_BYTES: f64 = 0.75 * GB;
/// On the processor a brain with experts is memory-mapped: about half of it stays in RAM.
pub const MMAP_SHARE: f64 = 0.5;
/// Fewer layers than this share on the graphics isn't worth the copy.
pub const MIN_LAYER_SHARE: f64 = 0.25;
/// The share of the graphics room a brain may use after running out of memory: all, half, then none.
pub const SHARES: [f64; 3] = [1.0, 0.5, 0.0];
/// conductor.js: on built-in graphics the Conductor reads at most this step, and takes a bigger load step only while
/// the free memory left after it stays at or above APU_FLOOR. APU_STEP_BYTES is the working memory a step costs per
/// token (a guess on the high side, as in Bob).
pub const FLOOR: f64 = 1.5 * GB;
pub const STEP_BYTES: f64 = 512.0 * 1024.0;
/// engine-care.js MIN_SHRINK_CTX: the chat memory is never halved below this.
pub const MIN_CTX: u64 = 8192;

pub fn holdback_gb(cfg: &Value) -> f64 {
    // Number(cfg.apuHoldbackGB): a missing key is NaN (the default), null is 0.
    match cfg.get("apuHoldbackGB") {
        Some(v) => {
            let n = super::js::num(Some(v));
            if n.is_finite() && (0.0..=8.0).contains(&n) {
                n
            } else {
                HOLDBACK_DEFAULT_GB
            }
        }
        _ => HOLDBACK_DEFAULT_GB,
    }
}

pub fn keep_bytes(cfg: &Value) -> f64 {
    holdback_gb(cfg).max(KEEP_MIN_GB) * GB
}

/// llama.cpp's working buffers for one step: about 0.5 GB at 512, more at a bigger step.
pub fn compute_bytes(ubatch: f64) -> f64 {
    let u = if ubatch.is_finite() && ubatch != 0.0 { ubatch } else { 512.0 }.max(64.0);
    (0.5 * GB * (u / 512.0).max(1.0)).round()
}

/// What a brain needs: `card` wholly on the graphics, `cpu` on the processor alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Need {
    pub file: f64,
    pub kv: f64,
    pub work: f64,
    pub card: f64,
    pub cpu: f64,
}

pub fn need(file_bytes: f64, kv_bytes: f64, ubatch: f64, extra_bytes: f64, experts: u64) -> Option<Need> {
    if file_bytes.is_nan() || file_bytes <= 0.0 {
        return None;
    }
    let work = compute_bytes(ubatch);
    let extra = extra_bytes.max(0.0);
    let mapped = if experts > 1 { (file_bytes * MMAP_SHARE).round() } else { file_bytes };
    Some(Need { file: file_bytes, kv: kv_bytes, work, card: file_bytes + extra + kv_bytes + work + DRIVER_BYTES, cpu: mapped + extra + kv_bytes + work })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    Card,
    Split(u64),
    Cpu,
}

/// apuPlace: where the brain goes, with the room on the graphics. free: free RAM now; carve: the set-aside for the
/// graphics Windows never counts as free; budget: the most the graphics may hold.
pub fn place(need: &Need, layers: u64, free: f64, keep: f64, carve: f64, budget: f64, share: f64) -> (Place, f64) {
    let room = (free - keep).max(0.0);
    let budget = if budget > 0.0 { budget } else { carve + room };
    let card_room = (budget.min(carve + room) * share.clamp(0.0, 1.0)).max(0.0);
    if share > 0.0 && need.card <= card_room {
        return (Place::Card, card_room);
    }
    let usable = card_room - need.work - DRIVER_BYTES;
    if share > 0.0 && layers > 0 && usable > 0.0 {
        let per = (need.file + need.kv) / layers as f64;
        let n = ((layers - 1) as f64).min((usable / per).floor());
        if n >= 1f64.max((layers as f64 * MIN_LAYER_SHARE).ceil()) {
            return (Place::Split(n as u64), card_room);
        }
    }
    (Place::Cpu, card_room)
}

/// A step down after running out of memory: a smaller graphics share, or half the chat memory once the brain is on
/// the processor alone. None: nothing smaller to try.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Share(f64),
    Ctx(u64),
}

pub fn next_step(share: f64, ctx: u64, cpu: bool) -> Option<Step> {
    if !cpu {
        let i = SHARES.iter().position(|s| *s == share).unwrap_or(0);
        if let Some(n) = SHARES.get(i + 1) {
            return Some(Step::Share(*n));
        }
    }
    (ctx > MIN_CTX).then(|| Step::Ctx(MIN_CTX.max((ctx as f64 / 2.0 / 1024.0).floor() as u64 * 1024)))
}

/// stepWords, for the logbook and the notes.
pub fn step_words(s: Step) -> String {
    match s {
        Step::Share(x) if x == 0.0 => "on the processor alone".into(),
        Step::Share(x) => format!("with {}% of the graphics room", (x * 100.0).round()),
        Step::Ctx(c) => format!("with a {}K chat memory", (c as f64 / 1024.0).round()),
    }
}

/// conductor.js apuStepOk: a bigger reading step only while the memory left after it stays above the floor.
pub fn step_ok(from: u64, to: u64, free: f64) -> bool {
    if to <= from {
        return true;
    }
    if to > super::extras::APU_MAX_STEP {
        return false;
    }
    free - (to - from) as f64 * STEP_BYTES >= FLOOR
}

/// What a brain may use on built-in graphics after running out of memory before (engine-care.json apuFit[model]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rec {
    pub share: f64,
    pub max_ctx: u64,
}

fn care_file(data: &Path) -> std::path::PathBuf {
    data.join("engine-care.json")
}

/// The records kept in engine-care.json (Bob's file; Lightsmith reads and writes only its apuFit part).
pub fn load(data: &Path) -> BTreeMap<String, Rec> {
    let v: Value = std::fs::read_to_string(care_file(data)).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or(Value::Null);
    from_json(&v["apuFit"])
}

pub fn from_json(v: &Value) -> BTreeMap<String, Rec> {
    let mut out = BTreeMap::new();
    for (k, r) in v.as_object().into_iter().flatten() {
        let share = r.get("share").and_then(Value::as_f64).filter(|s| s.is_finite()).unwrap_or(1.0);
        let max_ctx = r.get("maxCtx").and_then(Value::as_f64).filter(|c| c.is_finite() && *c > 0.0).map_or(0, |c| c as u64);
        out.insert(k.clone(), Rec { share, max_ctx });
    }
    out
}

/// Keeps one brain's record in engine-care.json, leaving the rest of the file as it was.
pub fn save(data: &Path, model: &str, rec: Rec, at: &str, why: &str) {
    let f = care_file(data);
    let mut v: Value = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_else(|| json!({}));
    if !v.is_object() {
        v = json!({});
    }
    if !v["apuFit"].is_object() {
        v["apuFit"] = Value::Object(Map::new());
    }
    let mut r = v["apuFit"][model].as_object().cloned().unwrap_or_default();
    r.insert("share".into(), if rec.share.fract() == 0.0 { json!(rec.share as i64) } else { json!(rec.share) });
    if rec.max_ctx > 0 {
        r.insert("maxCtx".into(), json!(rec.max_ctx));
    }
    r.insert("at".into(), json!(at));
    r.insert("why".into(), json!(why.chars().take(120).collect::<String>()));
    v["apuFit"][model] = Value::Object(r);
    let _ = std::fs::create_dir_all(data);
    let _ = std::fs::write(&f, serde_json::to_string_pretty(&v).unwrap_or_default());
}

/// engine-care.js memoryFailure: the engine's words say it ran out of memory.
pub fn memory_failure(text: &str) -> bool {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"(?i)out of memory|cudaMalloc failed|failed to allocate|ErrorOutOfDeviceMemory|unable to allocate|alloc.*(buffer|memory).*fail|not enough memory").unwrap()).is_match(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brain_goes_where_it_fits() {
        // 4B dense, 2.5 GB file, 1 GB chat memory, on a 16 GB machine with 10 GB free and 4 GB carved out.
        let n = need(2.5 * GB, 1.0 * GB, 512.0, 0.0, 0).unwrap();
        assert_eq!(n.work, 0.5 * GB);
        assert_eq!(n.card, 2.5 * GB + 1.0 * GB + 0.5 * GB + DRIVER_BYTES);
        let (p, _) = place(&n, 36, 10.0 * GB, keep_bytes(&json!({})), 3.5 * GB, 0.0, 1.0);
        assert_eq!(p, Place::Card);
        // Little room: part of the layers.
        let (p, _) = place(&n, 36, 4.0 * GB, GB, 0.0, 0.0, 1.0);
        assert!(matches!(p, Place::Split(n) if n >= 9 && n < 36), "{p:?}");
        // Half the share after running out of memory, and nothing at share 0.
        assert_eq!(place(&n, 36, 10.0 * GB, GB, 3.5 * GB, 0.0, 0.0).0, Place::Cpu);
        assert_eq!(next_step(1.0, 32768, false), Some(Step::Share(0.5)));
        assert_eq!(next_step(0.5, 32768, false), Some(Step::Share(0.0)));
        assert_eq!(next_step(0.0, 32768, false), Some(Step::Ctx(16384)));
        assert_eq!(next_step(0.0, 8192, true), None);
        assert_eq!(step_words(Step::Share(0.5)), "with 50% of the graphics room");
        assert!(step_ok(512, 2048, 4.0 * GB) && !step_ok(512, 4096, 40.0 * GB) && !step_ok(512, 2048, 1.6 * GB));
        assert!(memory_failure("vk::Device::allocateMemory: ErrorOutOfDeviceMemory") && !memory_failure("bind failed"));
        assert_eq!(keep_bytes(&json!({ "apuHoldbackGB": 3 })), 3.0 * GB);
        assert_eq!(keep_bytes(&json!({ "apuHoldbackGB": 12 })), GB);
    }

    #[test]
    fn records_keep_the_rest_of_the_care_file() {
        let d = std::env::temp_dir().join(format!("ls-apu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("engine-care.json"), r#"{"templates":["x"],"apuFit":{"a":{"share":0.5}}}"#).unwrap();
        save(&d, "b", Rec { share: 0.0, max_ctx: 16384 }, "2026-12-21 09:00", "out of memory");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(d.join("engine-care.json")).unwrap()).unwrap();
        assert_eq!(v["templates"], json!(["x"]));
        let r = load(&d);
        assert_eq!(r["a"], Rec { share: 0.5, max_ctx: 0 });
        assert_eq!(r["b"], Rec { share: 0.0, max_ctx: 16384 });
        let _ = std::fs::remove_dir_all(&d);
    }
}
