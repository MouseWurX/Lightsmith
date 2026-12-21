// Hot experts on the card (Bob's src/hot-experts.js hotArgs and parseCacheLog; settings hotExperts, hotExpertsGB,
// hotExpertsCopy). A brain made of experts that doesn't fit the card keeps part of its experts in RAM; Lamplight's
// expert cache (--moe-cache-mib, with --moe-cache-cpu-share 1 a missed expert is worked out on the processor) keeps the
// busiest ones on the card. Lamplight patch 0016 fills it at load from a ranking file named in LLAMA_MOE_CACHE_RANKING,
// made by the Lab's Calibrate (one profile per kind of job, <data>/hot-experts/<brain>-<kind>.json beside its
// .ranking). A profile whose brain file changed since (size or date) isn't passed at all; the engine refuses a wrong
// one out loud and fills the stock way.

use super::extras::{data_dir, has, has_any, ranking_file, sv, Env, RANKING_ENV};
use super::js::{at, is_true};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const HOT_KINDS: [&str; 5] = ["mixed", "coding", "office", "research", "chat"];
/// The first engine build that knows --moe-cache-cpu-share (llama.cpp b12359).
pub const HOT_FROM_BUILD: u64 = 12359;
pub const VERBOSITY_FLAGS: [&str; 6] = ["-lv", "--verbosity", "--log-verbosity", "-v", "--verbose", "--log-verbose"];
const PARTLY: [&str; 6] = ["--fit", "--n-cpu-moe", "-ncmoe", "--cpu-moe", "-ot", "--override-tensor"];

/// hotCacheMB: room for the cache on the card in MB, set by hand (hotExpertsGB, 1 to 12 GB) or a quarter of the
/// card, at most 4 GB. 0 when the card's size is unknown.
pub fn hot_cache_mb(cfg: &Value) -> u64 {
    let hand = super::js::num(cfg.get("hotExpertsGB"));
    if hand.is_finite() && (1.0..=12.0).contains(&hand) {
        return (hand * 1024.0).round() as u64;
    }
    let card = super::js::num0(Some(if super::js::truthy(&cfg["gpuVramGB"]) { &cfg["gpuVramGB"] } else { &cfg["cardGB"] }));
    if card > 0.0 {
        ((card / 4.0).min(4.0) * 1024.0).round() as u64
    } else {
        0
    }
}

/// kindFor: which profile a brain loads, from the jobs it holds; a brain doing several kinds gets the mixed one.
pub fn kind_for(cfg: &Value, model: &str) -> &'static str {
    let mut kinds: Vec<&'static str> = Vec::new();
    if let Some(m) = cfg["models"].as_object() {
        for (job, v) in m {
            if v.as_str() != Some(model) {
                continue;
            }
            let k = match job.as_str() {
                "coder" | "coding" | "code" => "coding",
                "office" => "office",
                "research" | "deep" | "thinker" => "research",
                "bob" | "quick" | "chat" => "chat",
                _ => continue,
            };
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        }
    }
    if kinds.len() == 1 {
        kinds[0]
    } else {
        "mixed"
    }
}

pub fn profile_file(cfg: &Value, model: &str, kind: &str) -> PathBuf {
    let r = ranking_file(cfg, model, kind);
    r.with_extension("json")
}

/// brainId: "<file name>:<size>:<modified, ms>", or "" when the file can't be read.
pub fn brain_id(gguf: &Path) -> String {
    let Ok(m) = std::fs::metadata(gguf) else { return String::new() };
    let ms = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
    format!("{}:{}:{}", gguf.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), m.len(), ms.round() as i64)
}

fn load_profile(cfg: &Value, model: &str, kind: &str) -> Option<Value> {
    let t = std::fs::read_to_string(profile_file(cfg, model, kind)).ok()?;
    let p: Value = serde_json::from_str(&t).ok()?;
    (at(&p, &["stamp", "kind"]).as_str() == Some(kind)).then_some(p)
}

/// What hotArgs decided for one load.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hot {
    pub args: Vec<String>,
    pub env: Env,
    pub kind: String,
    pub seeded: bool,
    pub stale: String,
}

/// hotArgs: the engine flags and environment for one load. Only with the switch on, a brain on the card with part of
/// its experts in RAM, an engine new enough, and room for the cache. Without a usable profile the cache still runs
/// (it fills as words come), and `stale` says why the profile wasn't used.
pub fn hot_args(cfg: &Value, model: &str, args: &[String], cpu: bool, build: u64, gguf: Option<&Path>) -> Hot {
    let none = Hot::default();
    if !is_true(&cfg["hotExperts"]) || cpu || build < HOT_FROM_BUILD || has(args, "--moe-cache-mib") || !has_any(args, &PARTLY) {
        return none;
    }
    let mb = hot_cache_mb(cfg);
    if mb == 0 {
        return none;
    }
    let copy = cfg["hotExpertsCopy"].get(model).is_some_and(|v| *v == Value::Bool(true));
    let mut cache = vec!["--moe-cache-mib".to_string(), mb.to_string(), "--moe-cache-cpu-share".into(), if copy { "0".into() } else { "1".into() }];
    // The engine's info lines (the fingerprint, the ranked fill) show only from -lv 4.
    if !has_any(args, &VERBOSITY_FLAGS) {
        cache.extend(sv(&["-lv", "4"]));
    }
    let mut kind = kind_for(cfg, model);
    if !ranking_file(cfg, model, kind).exists() {
        kind = "mixed";
    }
    if !ranking_file(cfg, model, kind).exists() {
        return Hot { args: cache, ..none };
    }
    let prof = load_profile(cfg, model, kind);
    let now = gguf.map(brain_id).unwrap_or_default();
    let stale = match &prof {
        None => format!("the {kind} profile can't be read"),
        Some(p) if !super::js::truthy(at(p, &["stamp", "fingerprint"])) => format!("the {kind} profile has no brain fingerprint (made before Nov 16)"),
        Some(p) if !now.is_empty() && at(p, &["stamp", "brain"]).as_str() != Some(now.as_str()) => format!("the brain file changed since the {kind} profile was made (Calibrate again)"),
        _ => String::new(),
    };
    if !stale.is_empty() {
        return Hot { args: cache, stale, ..none };
    }
    let mut env = Env::new();
    env.insert(RANKING_ENV.into(), ranking_file(cfg, model, kind).to_string_lossy().into_owned());
    Hot { args: cache, env, kind: kind.into(), seeded: true, stale: String::new() }
}

/// The logbook line for a load with the cache, as Bob writes it.
pub fn hot_line(model: &str, h: &Hot) -> Option<String> {
    let mb = h.args.get(1)?;
    let how = if h.seeded {
        format!("filled from the {} profile", h.kind)
    } else if !h.stale.is_empty() {
        format!("NOT filled from a profile: {}, so it fills as words come", h.stale)
    } else {
        "no profile yet (Calibrate makes one), so it fills as words come".into()
    };
    Some(format!("{model}: hot experts on the card, {mb} MB, {how}"))
}

/// parseCacheLog, the part read after a load: ("refused", why) when the engine refused the ranking, ("filled", n, MiB)
/// when it filled the cache from it. The logbook line, or None.
pub fn cache_log_line(model: &str, text: &str) -> Option<String> {
    use std::sync::OnceLock;
    static REFUSED: OnceLock<regex::Regex> = OnceLock::new();
    static FILLED: OnceLock<regex::Regex> = OnceLock::new();
    let refused = REFUSED.get_or_init(|| regex::Regex::new(r"!!! MoE cache ranking NOT USED: (.*?) \(([^()]*)\)\. The cache fills the stock way").unwrap());
    if let Some(c) = refused.captures(text) {
        return Some(format!("{model}: WARNING: the engine refused the hot-expert profile ({}), so the cache fills as words come. Calibrate again.", &c[1]));
    }
    let filled = FILLED.get_or_init(|| regex::Regex::new(r"ranked fill: (\d+) experts \(([\d.]+) MiB\)").unwrap());
    let c = filled.captures(text)?;
    let mib: f64 = c[2].parse().unwrap_or(0.0);
    Some(format!("{model}: hot experts: {} experts ({} MiB) on the card from the profile.", &c[1], mib.round() as i64))
}

/// Where the profiles live (hotDir).
pub fn hot_dir(cfg: &Value) -> PathBuf {
    data_dir(cfg).join("hot-experts")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-hot-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_cache_needs_the_switch_a_new_engine_and_experts_in_ram() {
        let cfg = json!({ "hotExperts": true, "gpuVramGB": 16, "dataDir": "/nowhere" });
        let fit = args(&["--fit", "on"]);
        assert_eq!(hot_args(&json!({ "gpuVramGB": 16 }), "m", &fit, false, 12400, None), Hot::default());
        assert_eq!(hot_args(&cfg, "m", &fit, true, 12400, None), Hot::default(), "processor");
        assert_eq!(hot_args(&cfg, "m", &fit, false, 12000, None), Hot::default(), "old engine");
        assert_eq!(hot_args(&cfg, "m", &args(&["-ngl", "99"]), false, 12400, None), Hot::default(), "all on the card");
        assert_eq!(hot_args(&cfg, "m", &args(&["--fit", "on", "--moe-cache-mib", "100"]), false, 12400, None), Hot::default(), "set by hand");
        assert_eq!(hot_args(&json!({ "hotExperts": true }), "m", &fit, false, 12400, None), Hot::default(), "card size unknown");
        let h = hot_args(&cfg, "m", &fit, false, 12400, None);
        assert_eq!(h.args, args(&["--moe-cache-mib", "4096", "--moe-cache-cpu-share", "1", "-lv", "4"]));
        assert!(!h.seeded);
        assert_eq!(hot_line("m", &h).unwrap(), "m: hot experts on the card, 4096 MB, no profile yet (Calibrate makes one), so it fills as words come");
        let small = json!({ "hotExperts": true, "cardGB": 6, "hotExpertsCopy": { "m": true }, "dataDir": "/nowhere" });
        assert_eq!(hot_args(&small, "m", &args(&["--n-cpu-moe", "20", "-lv", "3"]), false, 12400, None).args, args(&["--moe-cache-mib", "1536", "--moe-cache-cpu-share", "0"]));
        assert_eq!(hot_cache_mb(&json!({ "hotExpertsGB": 2.5, "gpuVramGB": 16 })), 2560);
        assert_eq!(hot_cache_mb(&json!({ "hotExpertsGB": 20, "gpuVramGB": 8 })), 2048);
    }

    #[test]
    fn a_profile_seeds_the_cache_only_while_the_brain_file_is_the_same() {
        let d = dir("seed");
        let gguf = d.join("M.gguf");
        std::fs::write(&gguf, b"weights").unwrap();
        let cfg = json!({ "hotExperts": true, "gpuVramGB": 16, "dataDir": d.to_string_lossy(), "models": { "coder": "m-1", "bob": "other" } });
        assert_eq!(kind_for(&cfg, "m-1"), "coding");
        std::fs::create_dir_all(hot_dir(&cfg)).unwrap();
        let fit = args(&["--fit", "on"]);
        // Only a mixed profile: the coding job falls back to it.
        std::fs::write(ranking_file(&cfg, "m-1", "mixed"), "bob-moe-ranking 2 0123456789abcdef x\n0 1 5\n").unwrap();
        let stamp = |brain: &str| json!({ "model": "m-1", "stamp": { "kind": "mixed", "fingerprint": "0123456789abcdef", "brain": brain } }).to_string();
        std::fs::write(profile_file(&cfg, "m-1", "mixed"), stamp(&brain_id(&gguf))).unwrap();
        let h = hot_args(&cfg, "m-1", &fit, false, 12400, Some(&gguf));
        assert!(h.seeded);
        assert_eq!(h.kind, "mixed");
        assert_eq!(h.env[RANKING_ENV], ranking_file(&cfg, "m-1", "mixed").to_string_lossy());
        assert_eq!(hot_line("m-1", &h).unwrap(), "m-1: hot experts on the card, 4096 MB, filled from the mixed profile");
        std::fs::write(profile_file(&cfg, "m-1", "mixed"), stamp("M.gguf:1:2")).unwrap();
        let h = hot_args(&cfg, "m-1", &fit, false, 12400, Some(&gguf));
        assert!(!h.seeded && h.env.is_empty());
        assert_eq!(h.stale, "the brain file changed since the mixed profile was made (Calibrate again)");
        std::fs::write(profile_file(&cfg, "m-1", "mixed"), "{").unwrap();
        assert_eq!(hot_args(&cfg, "m-1", &fit, false, 12400, Some(&gguf)).stale, "the mixed profile can't be read");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_engines_words_about_the_cache() {
        assert_eq!(cache_log_line("m", "x\nllama_moe_cache: ranked fill: 412 experts (3071.6 MiB) from /p\n").unwrap(), "m: hot experts: 412 experts (3072 MiB) on the card from the profile.");
        let refused = "!!! MoE cache ranking NOT USED: fingerprint differs (/d/m-mixed.ranking). The cache fills the stock way.";
        assert!(cache_log_line("m", refused).unwrap().contains("refused the hot-expert profile (fingerprint differs)"));
        assert_eq!(cache_log_line("m", "nothing"), None);
        assert_eq!(kind_for(&json!({ "models": { "bob": "a", "office": "a" } }), "a"), "mixed");
        assert_eq!(kind_for(&json!({ "models": { "bob": "a", "tinker": "a" } }), "a"), "chat", "Bob has no kind for the coding job tinker");
        assert_eq!(kind_for(&json!({}), "a"), "mixed");
    }
}
