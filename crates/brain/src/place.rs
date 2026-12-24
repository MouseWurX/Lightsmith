// Where a brain sits and how much it keeps in mind (the Brains page's Set up, Settings' context menu, GUPPI's
// calibration): GET /api/brain-place (server.js brainPlaceView, brain-place.js), GET /api/brain-ctx (brainCtxView,
// model-ctx.js) and GET /api/guppi-cal (guppi-calibrate.js guppiCalView, guppi-profile.js).
//
// What the engine says about a brain is read the way Bob's engine object reads it (llamacpp.js placeInfo, kvGB,
// maxCtx, stretchMax, roomFor; ollama.js maxCtx): the brain file's header (engine/gguf.rs), the engine's --help for
// the chat memory types it has (kvCaps, asked once per engine file), and the computer's memory from the `Machine`.
// Calibration results are read from <data>/lab/calibrate and GUPPI's profile from <data>/conductor/pc-profile.json.
//
// Node's Lab job (a calibration running now) lives in Node's memory, so job and run read as nothing running here
// (cut-over, PORT.md). Nothing is written.

use crate::config::{self, Machine};
use crate::engine::{args as eargs, extras, gguf, Caps};
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

// ---------------------------------------------------------------- model-ctx.js

/// sessions.js CTX_CHOICES: the sizes every brain menu offers, up to what the brain was made for.
/// 512K and 1M are for models made for them (Qwen 4 is trained for 1M).
pub const CTX_CHOICES: [u64; 8] = [8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576];
/// Extended context's stretched sizes: 512K and 1M, and 2M and 4M for Qwen 4 (made for 1M, stretched up to 4 times).
pub const STRETCH_CHOICES: [u64; 4] = [524288, 1048576, 2097152, 4194304];
/// When a brain's own limit can't be read, only sizes every brain handles are offered.
pub const SAFE_CTX: u64 = 32768;
/// sessions.js DEFAULT_CTX.light: a Gaming session's own size.
pub const GAMING_CTX: u64 = 32768;
/// sessions.js DEFAULT_CTX.normal.
pub const NORMAL_CTX: u64 = 32768;
/// About 1.5 GB of working room a loaded brain needs beside its file and chat memory.
pub const WORK_BYTES: f64 = 1.5 * 1073741824.0;
const GIB: f64 = 1073741824.0;

pub fn all_ctx() -> impl Iterator<Item = u64> {
    CTX_CHOICES.into_iter().chain(STRETCH_CHOICES.into_iter().filter(|v| !CTX_CHOICES.contains(v)))
}

/// KV_BYTES: bytes per number of each chat memory type.
fn kv_type(t: &str) -> Option<f64> {
    Some(match t.to_lowercase().as_str() {
        "f32" => 4.0,
        "f16" | "bf16" => 2.0,
        "q8_0" => 34.0 / 32.0,
        "q5_1" => 24.0 / 32.0,
        "q5_0" => 22.0 / 32.0,
        "q4_1" => 20.0 / 32.0,
        "q4_0" | "iq4_nl" => 18.0 / 32.0,
        "q3_0" => 14.0 / 32.0,
        "q2_kv" => 10.0 / 32.0,
        _ => return None,
    })
}

/// kvBytes: what the chat memory costs for a context, from the brain's numbers per token (its shape), the memory's
/// flags (-ctk/-ctv; none: 8-bit) and Progressive Memory's steps. None when the shape isn't known.
pub fn kv_bytes(per_token: Option<u64>, ctx: f64, args: &[String], tiers: &str, slack: f64) -> Option<f64> {
    let per = per_token.filter(|p| *p > 0)? as f64;
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN fails the test, as in JS
    if !(ctx > 0.0) {
        return None;
    }
    // args.findIndex(...) is -1 when the flag isn't there, and args[-1 + 1] is then the first flag: kept as in Node.
    let ty = |flags: &[&str]| {
        let i = args.iter().position(|a| flags.contains(&a.as_str())).map(|i| i + 1).unwrap_or(0);
        args.get(i).and_then(|t| kv_type(t)).unwrap_or(2.0)
    };
    let kv = if args.is_empty() { kv_type("q8_0").unwrap() } else { (ty(&["-ctk", "--cache-type-k"]) + ty(&["-ctv", "--cache-type-v"])) / 2.0 };
    let n = |s: Option<&str>| s.map(js::str_number).filter(|x| !x.is_nan() && *x != 0.0).unwrap_or(0.0);
    let t_of = |s: Option<&str>| kv_type(s.unwrap_or("undefined")).unwrap_or(2.0);
    let mut extra = 0.0;
    for step in tiers.split(',').filter(|s| !s.is_empty()) {
        let p: Vec<&str> = step.split(':').collect();
        if step.starts_with("sink:") {
            extra += ((n(p.get(2).copied()) + 2.0) / 256.0).ceil() * 256.0 * t_of(p.get(1).copied());
            continue;
        }
        let ring = ((n(p.get(1).copied()) + slack) / 256.0).ceil() * 256.0;
        extra += ring * t_of(p.first().copied());
    }
    Some(js::round(per * (ctx * kv + extra)))
}

/// needBytes: the file, the chat memory and the working room, or None when either can't be told.
pub fn need_bytes(file_bytes: f64, per_token: Option<u64>, ctx: f64, args: &[String], tiers: &str) -> Option<f64> {
    let kv = kv_bytes(per_token, ctx, args, tiers, 4096.0)?;
    (file_bytes > 0.0).then_some(file_bytes + kv + WORK_BYTES)
}

/// roomBytes: the graphics card plus the RAM, less what the system keeps (6 GB; 3 GB with 16 GB or less).
pub fn room_bytes(ram: f64, card: f64) -> f64 {
    let keep = if ram <= 16.0 * GIB { 3.0 } else { 6.0 } * GIB;
    (ram - keep).max(0.0) + card.max(0.0)
}

// ---------------------------------------------------------------- the automatic size, fitted to this computer

/// What the automatic context size is worked out from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// The model's file, every part of it that is held in memory.
    pub file: f64,
    /// Chat memory for one token, as the shape gives it (Shape::per_token).
    pub per_token: u64,
    /// A mixture of experts.
    pub experts: bool,
    /// The graphics card's memory; 0 without a card, or when the graphics share the RAM.
    pub card: f64,
    /// RAM the model may take: what is free less the margin.
    pub ram: f64,
    /// The engine reads long prompts in large steps (extras::conductor_on).
    pub big_steps: bool,
}

/// The smallest size picked automatically: less doesn't hold the instructions, the tools and a chat.
pub const AUTO_MIN: u64 = 32768;

/// The RAM a model needs at a context size. The attention mask (4 bytes for each token of context and of the reading
/// step) is in RAM. A mixture of experts that is larger than the card is counted whole: on the one computer measured
/// (32 GB of RAM, a 16 GB card, a 20.8 GB model) the engine held 20.6 GB of RAM while the card was full as well. Any
/// other model takes RAM only for what the card has no room for.
fn ram_need(f: &Fit, ctx: u64, kv: f64) -> f64 {
    let split = extras::cond_cache_wanted(f.experts as u64, f.file, f.card);
    let step = if f.big_steps && split { extras::read_step_for(ctx) } else { 2048 };
    let mask = ctx as f64 * step as f64 * 4.0;
    // The experts kept on the card (COND_CACHE_MIB) share it with the chat memory and the working room.
    let on_card = kv + WORK_BYTES + if split { extras::COND_CACHE_MIB as f64 * 1048576.0 } else { f.file };
    mask + (on_card - f.card).max(0.0) + if split { f.file } else { 0.0 }
}

/// The largest size up to `most` that fits, never under AUTO_MIN. `kv` gives the chat memory's bytes at a size.
pub fn auto_ctx(f: &Fit, most: u64, kv: &dyn Fn(u64) -> f64) -> u64 {
    CTX_CHOICES.into_iter().rev().filter(|c| *c <= most && *c > AUTO_MIN).find(|c| ram_need(f, *c, kv(*c)) <= f.ram).unwrap_or(AUTO_MIN.min(most))
}

/// Free RAM left for the system and other programs: 9% of the RAM, 1.5 to 4 GB (the memory ladder's own line).
fn free_margin(total: f64) -> f64 {
    crate::engine::memory_ladder::Limits::for_total(total / 1048576.0).shed_mib * 1048576.0
}

/// Every part of a split model file, or the file itself.
fn file_parts(f: &Path) -> Vec<PathBuf> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^(.*-)00001(-of-(\d{5})\.gguf)$").unwrap());
    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(c) = re.captures(&name) else { return vec![f.to_path_buf()] };
    let n: u32 = c[3].parse().unwrap_or(1);
    (1..=n.clamp(1, 999)).map(|i| f.with_file_name(format!("{}{i:05}{}", &c[1], &c[2]))).collect()
}

/// The sizes worked out, kept while a model is loaded: free RAM read then says nothing about where it could go.
static AUTO: Mutex<Option<HashMap<PathBuf, u64>>> = Mutex::new(None);

/// Lightsmith's own (Dec 24): the most context each model of the settings gets by itself on this computer, kept in the
/// job's copy of the settings (`autoCtx`, never saved) for the sizes status.rs and flow.rs pick. A size picked by hand
/// is not touched. `loaded`: a model is in memory now.
pub fn settle_auto(cfg: &mut Value, machine: &Machine, loaded: bool) {
    let mut names: Vec<String> = obj_entries(&cfg["models"]).into_iter().map(|(_, v)| v).chain(crate::status::session_brains(cfg).into_iter().map(|(_, v)| v)).filter_map(|v| v.as_str().map(String::from)).filter(|m| !m.is_empty()).collect();
    names.sort();
    names.dedup();
    let mut out = Map::new();
    {
        let look = Look::with_caps(cfg, machine, Caps::default());
        for m in names {
            if let Some(c) = look.auto_most(&m, loaded) {
                out.insert(m, json!(c));
            }
        }
    }
    cfg["autoCtx"] = Value::Object(out);
}

/// `ctx`, or less when this computer has no room for it (settle_auto).
pub fn auto_cap(cfg: &Value, model: &str, ctx: u64) -> u64 {
    cfg["autoCtx"][model].as_u64().map_or(ctx, |c| c.min(ctx))
}

pub fn ctx_label(v: u64) -> String {
    if v >= 1048576 && v.is_multiple_of(1048576) {
        format!("{}M", v / 1048576)
    } else {
        format!("{}K", js::round(v as f64 / 1024.0) as u64)
    }
}

/// choicesFor: the sizes to offer for a brain made for up to `max` (None: unknown); `stretch`, the most it can be
/// stretched to with Long memory on, adds the stretched sizes.
pub fn choices_for(max: Option<u64>, stretch: Option<u64>) -> Vec<u64> {
    let top = max.filter(|m| *m > 0).unwrap_or(SAFE_CTX);
    let mut out: Vec<u64> = CTX_CHOICES.into_iter().filter(|v| *v <= top).collect();
    if let Some(s) = stretch.filter(|s| *s > top) {
        out.extend(all_ctx().filter(|v| *v > top && *v <= s));
    }
    out
}

/// pickedCtx with the switch taken as on: the size picked by hand for this brain, if it is one the brain was made
/// for, or a stretched one it can reach with Long memory on.
pub fn picked_ctx(cfg: &Value, model: &str, max: Option<u64>, stretch: Option<u64>) -> Option<u64> {
    if model.is_empty() {
        return None;
    }
    let v = js::at(cfg, &["brainCtx", model]).and_then(Value::as_f64)?;
    let v = all_ctx().find(|c| *c as f64 == v)?;
    let past = match max {
        Some(m) if m > 0 => v > m,
        _ => STRETCH_CHOICES.contains(&v),
    };
    if past {
        return (extras::stretch_on(cfg) && max.is_some_and(|m| m > 0) && stretch.is_some_and(|s| s >= v)).then_some(v);
    }
    Some(v)
}

/// brain-asking.js fitCtx, for the sizes picked by hand (brainCtx): the settings a job reads keep only what will
/// really load. A size the model can't take (past its trained length with Extended context off, or past its stretch)
/// is dropped; a stretched one that doesn't fit this computer's card and RAM becomes the trained length; in Gaming no
/// pick is bigger than the Gaming size. Only the copy a job reads changes, never the saved settings.
pub fn settle_picks(cfg: &mut Value, machine: &Machine) {
    if cfg["brainCtxOn"] != Value::Bool(true) {
        return;
    }
    let Some(picks) = cfg["brainCtx"].as_object().cloned() else { return };
    let gaming = cfg["session"] == "light";
    let mut out = Map::new();
    for (model, v) in &picks {
        // The engine's --help isn't asked until a stretched size needs the room counted.
        let look = Look::with_caps(cfg, machine, Caps::default());
        let max = if look.llama { look.max_ctx(model) } else { None };
        let mut pick = if v.is_u64() { picked_ctx(cfg, model, max, look.stretch_max(model)) } else { None };
        if let (Some(p), Some(m)) = (pick, max) {
            if p > m && Look::new(cfg, machine).room_for(model, p)["fits"] == false {
                pick = Some(m);
            }
        }
        // The trained length itself is always one of the sizes for the models that stretch, except Qwen3's 40,960.
        let pick = pick.map(|p| if gaming { p.min(GAMING_CTX) } else { p }).map(|p| all_ctx().filter(|c| *c <= p).max().unwrap_or(p));
        if let Some(p) = pick {
            out.insert(model.clone(), json!(p));
        }
    }
    cfg["brainCtx"] = Value::Object(out);
}

/// sessions.js brainDefaults(model).ctx || DEFAULT_CTX.normal: Qwen3.6 35B gets its long default.
pub fn bobs_pick(model: &str) -> u64 {
    let long = regex_lite(model, true);
    if !long {
        return NORMAL_CTX;
    }
    if regex_lite(model, false) {
        131072
    } else {
        262144
    }
}

/// LONG_CODER (/qwen3\.6[-_ ]?35b/i) when `coder`, else /[-_]q3\b/i.
fn regex_lite(id: &str, coder: bool) -> bool {
    static RE: std::sync::OnceLock<(regex::Regex, regex::Regex)> = std::sync::OnceLock::new();
    let (a, b) = RE.get_or_init(|| (regex::Regex::new(r"(?i)qwen3\.6[-_ ]?35b").unwrap(), regex::Regex::new(r"(?i)[-_]q3\b").unwrap()));
    if coder {
        a.is_match(id)
    } else {
        // \b in JavaScript is ASCII; the ids are ASCII.
        b.is_match(id)
    }
}

/// ctxGuide: a short guideline for a brain (settings text, Bob in the third person).
pub fn ctx_guide(max: Option<u64>, pick: u64, gaming: bool, stretch: Option<u64>) -> String {
    let mut parts: Vec<String> = Vec::new();
    match max {
        None => parts.push(format!("The trained length of this model could not be read, so sizes stop at {}, which every model supports.", ctx_label(SAFE_CTX))),
        Some(m) => {
            parts.push(format!("Trained for up to {}.", ctx_label(m)));
            if pick > 0 {
                parts.push(format!("Automatic uses {}.", ctx_label(pick.min(m))));
            }
        }
    }
    if let (Some(s), Some(_)) = (stretch, max) {
        parts.push(format!("Extended context reaches {}, with slightly weaker short chats and slow reading when full.", ctx_label(s)));
    }
    if gaming {
        parts.push(format!("The Gaming role uses {} unless you choose another size.", ctx_label(GAMING_CTX)));
    }
    parts.join(" ")
}

// ---------------------------------------------------------------- the engine, as Node's engine object reads a brain

/// The engine's --help, kept per engine file (its path, size and time), as kvCaps asks it once per exe.
type HelpKey = (PathBuf, u64, Option<std::time::SystemTime>);
fn help_of(exe: &Path) -> Option<String> {
    static CACHE: Mutex<Option<HashMap<HelpKey, Option<String>>>> = Mutex::new(None);
    let meta = std::fs::metadata(exe).ok();
    let key = (exe.to_path_buf(), meta.as_ref().map(|m| m.len()).unwrap_or(0), meta.and_then(|m| m.modified().ok()));
    if let Some(hit) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return hit.clone();
    }
    let h = crate::engine::help_text(exe);
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, h.clone());
    h
}

/// Bob's engine as the routes see it: Lamplight (llamacpp.js) or Ollama (ollama.js), on this computer.
pub struct Look<'a> {
    pub cfg: &'a Value,
    pub machine: &'a Machine,
    /// cfg.engine === 'llamacpp': Bob's own engine runs the brains.
    pub llama: bool,
    /// kvCaps (memCaps): the chat memory types the engine's --help offers. All off for Ollama.
    pub caps: Caps,
    /// llamacpp.args when it is a list (flags set by hand).
    pub hand: Option<Vec<String>>,
}

impl<'a> Look<'a> {
    pub fn new(cfg: &'a Value, machine: &'a Machine) -> Self {
        let llama = cfg["engine"] == "llamacpp";
        let caps = if llama {
            let exe = eargs::exe_path(cfg, &machine.platform);
            eargs::kv_caps(&exe, help_of(&exe).as_deref(), &machine.platform)
        } else {
            Caps::default()
        };
        Look::with_caps(cfg, machine, caps)
    }

    /// The same with the engine's memory types given (tests).
    pub fn with_caps(cfg: &'a Value, machine: &'a Machine, caps: Caps) -> Self {
        let llama = cfg["engine"] == "llamacpp";
        let hand = match &cfg["llamacpp"]["args"] {
            Value::Array(a) => Some(a.iter().map(crate::engine::js::js_str).collect()),
            _ => None,
        };
        Look { cfg, machine, llama, caps: if llama { caps } else { Caps::default() }, hand }
    }

    /// llamacpp.js resolve(model).gguf: a brain set by hand in llamacpp.models, Bob's own copy of a catalogue brain,
    /// then Ollama's manifest. None when it can't be found.
    pub fn gguf_of(&self, model: &str) -> Option<PathBuf> {
        let o = &self.cfg["llamacpp"]["models"][model];
        match o {
            Value::Object(m) => return m.get("gguf").filter(|v| !v.is_null()).map(|v| PathBuf::from(crate::engine::js::js_str(v))),
            v if crate::engine::js::truthy(v) && !v.is_string() => return None,
            Value::String(s) if !s.is_empty() => return Some(PathBuf::from(s)),
            _ => {}
        }
        if let Some(own) = self.cfg.as_object().and_then(|c| config::catalog_file_for(c, model)) {
            return own.get("gguf").and_then(Value::as_str).map(PathBuf::from);
        }
        eargs::resolve(self.cfg, model).ok().map(|f| f.gguf)
    }

    fn info(&self, model: &str) -> Option<gguf::Info> {
        gguf::info(&self.gguf_of(model)?)
    }

    /// placeInfo: how many layers the brain file has (Bob's engine only).
    pub fn layers(&self, model: &str) -> Option<u64> {
        if !self.llama {
            return None;
        }
        self.info(model)?.shape.map(|s| s.layers).filter(|l| *l > 0)
    }

    /// kvGB: the chat memory at a context with the Standard (8-bit) type, in GB, one decimal.
    pub fn kv_gb(&self, model: &str, ctx: u64) -> Option<f64> {
        if !self.llama {
            return None;
        }
        let shape = self.info(model)?.shape?;
        let b = kv_bytes(Some(shape.per_token), ctx as f64, &extras::sv(&["-ctk", "q8_0", "-ctv", "q8_0"]), "", 4096.0)?;
        (b != 0.0).then(|| js::round(b / GIB * 10.0) / 10.0)
    }

    /// maxCtx: the longest context the brain was made for, from its header (Bob's engine) or from Ollama's
    /// /api/show (Ollama). None when it can't be read.
    pub fn max_ctx(&self, model: &str) -> Option<u64> {
        if self.llama {
            return self.info(model)?.ctx_train.filter(|c| *c > 0);
        }
        // Every engine but Bob's own is Ollama in Node (brain.js).
        let url = crate::models::ollama_url(self.cfg);
        let v = crate::models::ollama_call(&url, "POST", "/api/show", Some(&json!({ "model": model })), Duration::from_secs(30))?;
        let info = v.get("model_info")?.as_object()?;
        let (_, n) = info.iter().find(|(k, _)| k.ends_with(".context_length"))?;
        let n = js::number(Some(n));
        (n.is_finite() && n > 0.0).then_some(n as u64)
    }

    /// stretchMax(model, { evenOff: true }): the most this brain could be stretched to (Bob's engine only).
    pub fn stretch_max(&self, model: &str) -> Option<u64> {
        if !self.llama {
            return None;
        }
        extras::stretch_plan(&self.info(model)?).map(|(_, most)| most)
    }

    /// memArgs for this brain with the engine's memory types.
    fn mem_args(&self, model: &str) -> Vec<String> {
        extras::mem_args(self.cfg, model, self.hand.as_deref(), self.caps)
    }

    /// tiersFor: Progressive Memory's rings, then the sharp start, as the room counter adds them.
    fn tiers_for(&self, model: &str, ctx: u64) -> String {
        let hand = self.hand.clone().unwrap_or_default();
        let t = extras::tiers_env(self.cfg, model, ctx as f64, self.caps, &hand).get("LLAMA_KV_TIERS").cloned().unwrap_or_default();
        let s = extras::sink_env(self.cfg, model, ctx as f64, self.caps, &hand).get("LLAMA_KV_SINK").map(|s| format!("sink:{s}")).unwrap_or_default();
        [t, s].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(",")
    }

    /// The most context this model gets by itself here, or None when the file or the memory can't be read.
    fn auto_most(&self, model: &str, loaded: bool) -> Option<u64> {
        if !self.llama {
            return None;
        }
        let path = self.gguf_of(model)?;
        if loaded {
            if let Some(c) = AUTO.lock().unwrap().as_ref().and_then(|m| m.get(&path)) {
                return Some(*c);
            }
        }
        let info = gguf::info(&path)?;
        let shape = info.shape.as_ref()?;
        // Qwen 4's lookup table is read from the drive as needed; its builds keep it in the later parts.
        let parts = if extras::has_lookup_table(Some(&info)) { vec![path.clone()] } else { file_parts(&path) };
        let file: f64 = parts.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len() as f64).sum();
        let total = self.machine.total_mem? as f64;
        let keep = room_bytes(total, 0.0);
        // With a model in memory, free RAM says too little: the system's usual share is left out instead.
        let free = if loaded { keep } else { (self.machine.free_mem)().map_or(keep, |b| b as f64 - free_margin(total)) };
        let shared = self.cfg["sharedGraphics"] == Value::Bool(true);
        let fit = Fit { file, per_token: shape.per_token, experts: info.experts > 0, card: if shared { 0.0 } else { extras::card_gb(self.cfg) * GIB }, ram: free, big_steps: extras::conductor_on(self.cfg) };
        let args = self.mem_args(model);
        let most = bobs_pick(model).max(65536);
        let c = auto_ctx(&fit, most, &|c| kv_bytes(Some(fit.per_token), c as f64, &args, &self.tiers_for(model, c), 4096.0).unwrap_or(0.0));
        AUTO.lock().unwrap().get_or_insert_with(HashMap::new).insert(path, c);
        Some(c)
    }

    /// roomFor: whether a context fits this computer (the card plus RAM, less the system's share) before loading it.
    /// { fits, needGB, roomGB }, or fits: null when Bob can't tell.
    pub fn room_for(&self, model: &str, ctx: u64) -> Value {
        if !self.llama {
            return json!({ "fits": null });
        }
        let gb = |b: f64| js::num(js::round(b / GIB * 10.0) / 10.0);
        let Some(f) = self.gguf_of(model) else { return json!({ "fits": null }) };
        let Ok(meta) = std::fs::metadata(&f) else { return json!({ "fits": null }) };
        let per = gguf::info(&f).and_then(|i| i.shape).map(|s| s.per_token);
        let Some(need) = need_bytes(meta.len() as f64, per, ctx as f64, &self.mem_args(model), &self.tiers_for(model, ctx)) else { return json!({ "fits": null }) };
        let room = room_bytes(self.machine.total_mem.unwrap_or(0) as f64, extras::card_gb(self.cfg) * GIB);
        json!({ "fits": need <= room, "needGB": gb(need), "roomGB": gb(room) })
    }
}

// ---------------------------------------------------------------- calibration results (brain-calibrate.js)

/// lab-measure.js slugOf.
pub fn slug_of(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let t = out.trim_matches('-');
    let cut: String = t.chars().take(48).collect();
    if cut.is_empty() {
        "lab-brain".into()
    } else {
        cut
    }
}

fn data_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["dataDir"].as_str().unwrap_or(""))
}
fn calibrate_dir(cfg: &Value) -> PathBuf {
    data_dir(cfg).join("lab").join("calibrate")
}

/// `readJson(f, [])[0]`: the newest record of a calibration file (lab-measure.js readJson: no byte-order mark).
fn first_record(f: &Path) -> Option<Value> {
    match js::read_json_strict(f)? {
        Value::Array(a) => a.into_iter().next(),
        Value::Object(o) => o.get("0").cloned(),
        Value::String(s) => s.chars().next().map(|c| Value::String(c.to_string())),
        _ => None,
    }
}

/// calibrated: every brain with a calibration result here, from the newest record of each file, in name order.
pub fn calibrated(cfg: &Value) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(calibrate_dir(cfg)) else { return vec![] };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
        .iter()
        .filter(|n| n.ends_with(".json"))
        .filter_map(|n| first_record(&calibrate_dir(cfg).join(n)).and_then(|r| r.get("model").and_then(Value::as_str).filter(|m| !m.is_empty()).map(String::from)))
        .take(64)
        .collect()
}

/// calResult: this brain's newest calibration record, or None.
pub fn cal_result(cfg: &Value, model: &str) -> Option<Value> {
    first_record(&calibrate_dir(cfg).join(format!("{}.json", slug_of(model)))).filter(|v| truthy(Some(v)))
}

fn cal_view(cal: &Value) -> Value {
    let mut o = Map::new();
    for k in ["when", "best", "rows"] {
        if let Some(v) = get(cal, k) {
            o.insert(k.into(), v.clone());
        }
    }
    o.insert("speed".into(), if truthy(get(cal, "speed")) { cal["speed"].clone() } else { Value::Null });
    o.insert("speedRows".into(), if truthy(get(cal, "speedRows")) { cal["speedRows"].clone() } else { json!([]) });
    Value::Object(o)
}

// ---------------------------------------------------------------- the Lab's engine (lab.js tools, engines.js)

/// labEngineDirs: the Lab's engine folder first (Settings, Engines, or the Lab's own pick), then the others.
pub fn lab_engine_dirs(cfg: &Value) -> Vec<PathBuf> {
    let agent = PathBuf::from(cfg["agentDir"].as_str().unwrap_or(""));
    let be = agent.join("brain-engine");
    let plain = agent.join("llama.cpp");
    let brains = match &cfg["llamacpp"]["exe"] {
        v if crate::engine::js::truthy(v) => {
            let e = crate::engine::js::js_str(v);
            Path::new(&e).parent().map(Path::to_path_buf).unwrap_or_default()
        }
        _ => plain.clone(),
    };
    let pick = cfg["labEngine"].as_str().unwrap_or("");
    let in_be = |d: &Path| js::resolve(d).starts_with(js::resolve(&be));
    let first = match pick {
        "brainengine" => be.clone(),
        "llamacpp" => {
            if in_be(&brains) {
                plain.clone()
            } else {
                brains.clone()
            }
        }
        _ => brains.clone(),
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for d in [first, brains, be, plain] {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// lab.tools().server.found: whether the Lab's llama-server is on this computer.
pub fn lab_server_found(cfg: &Value, m: &Machine) -> bool {
    let name = if m.os() == "win" || m.platform == "win32" { "llama-server.exe" } else { "llama-server" };
    lab_engine_dirs(cfg).iter().any(|d| d.join(name).exists())
}

// ---------------------------------------------------------------- the routes

/// sessions.js sessionBrains(cfg) (what runs, not only what was picked).
pub fn session_brains(cfg: &Value) -> Vec<(String, Value)> {
    let m = &cfg["models"];
    let sb = &cfg["sessionBrains"];
    let t = |v: &Value| crate::engine::js::truthy(v);
    let or = |a: &Value, b: &Value| if t(a) { a.clone() } else { b.clone() };
    let small = if sb["small"] == "" { json!("") } else { or(&sb["small"], &json!("gemma4:e4b")) };
    let gaming = if sb["gaming"] == "" {
        json!("")
    } else if t(&sb["gaming"]) && !crate::engine::js::js_str(&sb["gaming"]).to_lowercase().contains("e4b") {
        sb["gaming"].clone()
    } else {
        json!("qwen3-4b")
    };
    let mut out = vec![
        ("small".to_string(), small),
        ("gaming".to_string(), gaming),
        ("coding".to_string(), or(&sb["coding"], &or(&m["tinker"], &m["bob"]))),
        ("office".to_string(), or(&sb["office"], &or(&m["ledger"], &m["bob"]))),
        ("deep".to_string(), or(&sb["deep"], &or(&m["reviewer"], &m["bob"]))),
    ];
    if cfg["oneBrain"] == true && t(&m["bob"]) {
        let keep = crate::status::gaming_brain_wanted(cfg);
        for (k, v) in out.iter_mut().filter(|(k, _)| !(keep && k == "gaming")) {
            *v = if k == "small" || k == "gaming" { json!("") } else { m["bob"].clone() };
        }
    }
    out
}

/// public/fit.js SLOT_NAMES.
pub fn slot_name(k: &str) -> Option<&'static str> {
    Some(match k {
        "bob" => "Brain",
        "small" => "Quick brain",
        "gaming" => "Gaming",
        "deep" => "Deep thinking",
        "tinker" => "Coding",
        "reviewer" => "Review",
        "eyes" => "Seeing pictures",
        "embed" => "Memory (finding past chats)",
        "voice" => "Hearing you",
        "speech" => "Voice",
        "image" => "Painter",
        "edit" => "Picture editor",
        "video" => "Video",
        "music" => "Music",
        "sfx" => "Sound effects",
        "ledger" => "Spreadsheets",
        "scout" => "Research",
        "painter" => "Prompt writer",
        "office" => "Office",
        "housekeeping" => "Housekeeping",
        "phone" => "Phone",
        _ => return None,
    })
}

fn obj_entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        _ => vec![],
    }
}

/// brainPlaceView: each brain in use (or with a setting or a calibration of its own), how many layers its file has
/// (null when Bob's engine doesn't run it), what was set by hand, its chat memory and its newest calibration.
pub fn place_view(cfg: &Value, m: &Machine, look: &Look) -> Value {
    let mut models: Vec<String> = Vec::new();
    let mut add = |v: &Value| {
        if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
            if !models.iter().any(|x| x == s) {
                models.push(s.to_string());
            }
        }
    };
    for (_, v) in obj_entries(&cfg["models"]) {
        add(&v);
    }
    for v in crate::models::session_brains_picked(cfg).values() {
        add(v);
    }
    for (k, _) in obj_entries(&cfg["brainPlace"]) {
        add(&Value::String(k));
    }
    for c in calibrated(cfg) {
        add(&Value::String(c));
    }
    let llama = look.llama;
    let mut brains = Map::new();
    for model in &models {
        let set = js::at(cfg, &["brainPlace", model]).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({ "mode": "auto" }));
        let mem_type = js::at(cfg, &["brainMemType", model]).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!("standard"));
        let turbo_mem = if cfg["turbo"] == true { json!(extras::mem_type_of(cfg, model, look.caps)) } else { Value::Null };
        let pinned = js::is_integer(js::at(cfg, &["llamacpp", "nCpuMoe", model]));
        let cal = cal_result(cfg, model).map(|c| cal_view(&c)).unwrap_or(Value::Null);
        brains.insert(
            model.clone(),
            json!({
                "layers": look.layers(model).map(|l| json!(l)).unwrap_or(Value::Null),
                "set": set,
                "memType": mem_type,
                "memQ3": llama && look.caps.q3,
                "memTiers": llama && look.caps.tiers,
                "turboMem": turbo_mem,
                "kv32": look.kv_gb(model, 32768).map(js::num).unwrap_or(Value::Null),
                "memEngine": llama,
                "pinned": pinned,
                "cal": cal,
            }),
        );
    }
    let mut out = json!({
        "engine": if truthy(get(cfg, "engine")) { cfg["engine"].clone() } else { json!("") },
        "brains": Value::Object(brains),
        "job": null,
        "busy": false,
        "engineHere": llama && lab_server_found(cfg, m),
    });
    js::normalize(&mut out);
    out
}

/// GET /api/brain-place.
pub fn brain_place(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let look = Look::new(&cfg, &b.machine);
    Reply::ok(place_view(&cfg, &b.machine, &look))
}

/// brainCtxView: each brain in a job, the most it was made for, the sizes to offer, Bob's pick and the size picked by
/// hand, with a short guide.
pub fn ctx_view(cfg: &Value, look: &Look) -> Value {
    let cat = crate::catalog::current(cfg);
    let mut jobs: Vec<(String, Vec<String>)> = Vec::new();
    let mut add = |model: &Value, label: String| {
        let Some(model) = model.as_str().filter(|s| !s.is_empty()) else { return };
        match jobs.iter_mut().find(|(m, _)| m == model) {
            Some((_, l)) => {
                if !l.contains(&label) {
                    l.push(label)
                }
            }
            None => jobs.push((model.to_string(), vec![label])),
        }
    };
    for (hat, model) in obj_entries(&cfg["models"]) {
        add(&model, slot_name(&hat).map(String::from).unwrap_or(hat));
    }
    for (k, model) in session_brains(cfg) {
        let label = slot_name(&k).map(String::from).unwrap_or_else(|| if k == "coding" { "Coding session".into() } else { k.clone() });
        add(&model, label);
    }
    let stretch_on = extras::stretch_on(cfg);
    let mut any_stretch = false;
    let mut brains = Vec::new();
    let mut on_cfg = cfg.clone();
    if let Some(o) = on_cfg.as_object_mut() {
        o.insert("brainCtxOn".into(), json!(true));
    }
    for (model, labels) in &jobs {
        let max = look.max_ctx(model);
        let pick = auto_cap(cfg, model, bobs_pick(model));
        let could = look.stretch_max(model);
        if could.is_some() {
            any_stretch = true;
        }
        let stretch = if stretch_on { could } else { None };
        let choices = choices_for(max, stretch);
        let mut room = Map::new();
        if let Some(mx) = max {
            for v in choices.iter().filter(|c| **c > mx) {
                room.insert(v.to_string(), look.room_for(model, *v));
            }
        }
        let bob_pick = match max {
            Some(mx) => pick.min(mx),
            None => pick.min(SAFE_CTX),
        };
        brains.push(json!({
            "model": model,
            "name": crate::catalog::friendly_name(&cat, model),
            "jobs": labels,
            "max": max,
            "choices": choices,
            "room": room,
            "bobPick": bob_pick,
            "picked": picked_ctx(&on_cfg, model, max, stretch),
            "guide": ctx_guide(max, pick, labels.iter().any(|l| l == "Gaming"), stretch),
        }));
    }
    let mut out = json!({ "on": cfg["brainCtxOn"] == true, "stretch": stretch_on, "canStretch": any_stretch && cfg["engine"] == "llamacpp", "brains": brains });
    js::normalize(&mut out);
    out
}

/// GET /api/brain-ctx.
pub fn brain_ctx(b: &Brain, _c: &Call) -> Reply {
    let mut cfg = b.cfg();
    settle_auto(&mut cfg, &b.machine, b.engine.main.current().is_some());
    let look = Look::new(&cfg, &b.machine);
    Reply::ok(ctx_view(&cfg, &look))
}

// ---------------------------------------------------------------- GUPPI's profile (guppi-profile.js, guppi-calibrate.js)

/// pcNow: this computer as a profile is matched against it.
pub fn pc_now(cfg: &Value, m: &Machine, be: u64) -> Value {
    let ram = m.total_mem.unwrap_or(0) as f64;
    json!({ "os": m.os(), "cardGB": js::num(extras::card_gb(cfg)), "ramGB": js::num(js::round(ram / GIB * 10.0) / 10.0), "sharedGraphics": cfg["sharedGraphics"] == true, "be": be })
}

/// Number(x || 0).
fn num_or0(v: Option<&Value>) -> f64 {
    if truthy(v) {
        js::number(v)
    } else {
        0.0
    }
}

/// pcChanged: '' when the profile was made on this computer as it is now, else why not.
pub fn pc_changed(saved: Option<&Value>, now: &Value) -> String {
    let Some(saved) = saved.filter(|s| truthy(Some(s))) else { return "no profile".into() };
    let now_be = now["be"].as_f64().unwrap_or(0.0);
    let same_be = matches!(get(saved, "be"), Some(Value::Number(n)) if n.as_f64() == Some(now_be));
    let or_s = |v: Option<&Value>, d: &str| if truthy(v) { js::string(v) } else { d.to_string() };
    if !same_be {
        return format!("it was made with Brain Engine {} and this is {}", or_s(get(saved, "be"), "?"), or_s(now.get("be"), "not Brain Engine"));
    }
    if (num_or0(get(saved, "cardGB")) - num_or0(now.get("cardGB"))).abs() >= 0.5 {
        return format!("it was made on a {} GB card and this one has {} GB", js::string(get(saved, "cardGB")), js::string(now.get("cardGB")));
    }
    if (num_or0(get(saved, "ramGB")) - num_or0(now.get("ramGB"))).abs() >= 1.0 {
        return format!("it was made with {} GB of RAM and this computer has {} GB", js::string(get(saved, "ramGB")), js::string(now.get("ramGB")));
    }
    if truthy(get(saved, "sharedGraphics")) != truthy(now.get("sharedGraphics")) {
        return "the graphics changed".into();
    }
    String::new()
}

/// readProfile: this computer's GUPPI profile, when it is one (v 1 with a brains list).
pub fn read_profile(cfg: &Value) -> Option<Value> {
    let dir = cfg["dataDir"].as_str().filter(|s| !s.is_empty())?;
    let p = js::read_json(&Path::new(dir).join("conductor").join("pc-profile.json"))?;
    (p.is_object() && p["v"] == 1 && truthy(get(&p, "brains")) && (p["brains"].is_object() || p["brains"].is_array())).then_some(p)
}

const ROW_KEYS: &[&str] = &["id", "step", "cache", "readTps", "tps", "firstWordS", "failed", "trip", "peakC", "smMedMHz", "minFreeMiB", "sameWords", "throttle"];

/// guppiCalView: what GUPPI found for each brain, whether the profile still fits this computer, and the job now.
pub fn guppi_view(cfg: &Value, now: &Value) -> Value {
    let p = read_profile(cfg);
    let brains: Vec<Value> = p
        .as_ref()
        .map(|p| {
            obj_entries(&p["brains"])
                .into_iter()
                .take(32)
                .map(|(model, b)| {
                    let or = |k: &str, d: Value| if truthy(get(&b, k)) { b[k].clone() } else { d };
                    let rows: Vec<Value> = js::concat_list(if truthy(get(&b, "rows")) { get(&b, "rows") } else { None })
                        .iter()
                        .map(|r| {
                            let mut o = Map::new();
                            for k in ROW_KEYS {
                                if let Some(v) = get(r, k) {
                                    o.insert((*k).into(), v.clone());
                                }
                            }
                            Value::Object(o)
                        })
                        .collect();
                    json!({
                        "model": model,
                        "name": or("name", json!(model)),
                        "when": or("when", json!("")),
                        "cap": or("cap", json!(0)),
                        "beatsBob": b["beatsBob"] == true,
                        "why": or("why", json!("")),
                        "rows": rows,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let stale = match &p {
        Some(p) => pc_changed(get(p, "pc"), now),
        None => String::new(),
    };
    let gpu = p.as_ref().and_then(|p| js::at(p, &["pc", "gpu"])).filter(|g| truthy(Some(g))).cloned().unwrap_or(json!(""));
    let mut out = json!({ "brains": brains, "stale": stale, "gpu": gpu, "run": null });
    js::normalize(&mut out);
    out
}

/// GET /api/guppi-cal. The engine build (beNo) is Lamplight's marker beside Bob's engine; 0 with Ollama.
pub fn guppi_cal(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let be = if cfg["engine"] == "llamacpp" { eargs::be_no(&eargs::exe_path(&cfg, &b.machine.platform)) } else { 0 };
    Reply::ok(guppi_view(&cfg, &pc_now(&cfg, &b.machine, be)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn chat_memory_is_sized_as_node_sizes_it() {
        // Qwen3.6 35B-A3B: 10 of 40 layers keep a memory, 2 heads of 256+256 numbers: 10240 numbers a token.
        assert_eq!(kv_bytes(Some(10240), 32768.0, &[], "", 4096.0), Some(js::round(10240.0 * 32768.0 * 34.0 / 32.0)));
        assert_eq!(kv_bytes(Some(10240), 32768.0, &s(&["-ctk", "q4_0", "-ctv", "f16"]), "", 4096.0), Some(js::round(10240.0 * 32768.0 * (18.0 / 32.0 + 2.0) / 2.0)));
        // No -ctk/-ctv: the first flag is read as the type (findIndex -1 + 1), here not a type, so 16-bit.
        assert_eq!(kv_bytes(Some(100), 1000.0, &s(&["-np", "2"]), "", 4096.0), Some(200000.0));
        // Progressive's rings and the sharp start add their copies.
        let t = kv_bytes(Some(1), 65536.0, &s(&["-ctk", "q3_0", "-ctv", "q3_0"]), "q8_0:8192,q4_0:16384,sink:f16:128", 4096.0).unwrap();
        let want = 65536.0 * 14.0 / 32.0 + 12288.0 * 34.0 / 32.0 + 20480.0 * 18.0 / 32.0 + 256.0 * 2.0;
        assert_eq!(t, js::round(want));
        assert_eq!(kv_bytes(None, 32768.0, &[], "", 4096.0), None);
        assert_eq!(kv_bytes(Some(1), 0.0, &[], "", 4096.0), None);
    }

    #[test]
    fn room_and_menus_follow_model_ctx() {
        assert_eq!(room_bytes(16.0 * GIB, 8.0 * GIB), 21.0 * GIB);
        assert_eq!(room_bytes(32.0 * GIB, 0.0), 26.0 * GIB);
        assert_eq!(room_bytes(2.0 * GIB, -1.0), 0.0);
        assert_eq!(choices_for(None, None), vec![8192, 16384, 32768]);
        assert_eq!(choices_for(Some(40960), Some(131072)), vec![8192, 16384, 32768, 65536, 131072]);
        assert_eq!(choices_for(Some(262144), Some(1048576)), vec![8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576]);
        assert_eq!(ctx_label(1048576), "1M");
        assert_eq!([ctx_label(2097152), ctx_label(4194304)], ["2M", "4M"]);
        // Qwen 4, made for 1M: up to 1M with no switch, 2M and 4M with Extended context on.
        assert_eq!(choices_for(Some(1048576), None).last(), Some(&1048576));
        assert_eq!(choices_for(Some(1048576), Some(4194304))[6..], [524288, 1048576, 2097152, 4194304]);
        let q4 = json!({ "brainCtxStretch": true, "brainCtx": { "q4": 4194304 } });
        assert_eq!(picked_ctx(&q4, "q4", Some(1048576), Some(4194304)), Some(4194304));
        assert_eq!(picked_ctx(&json!({ "brainCtx": { "q4": 4194304 } }), "q4", Some(1048576), Some(4194304)), None);
        assert_eq!(picked_ctx(&json!({ "brainCtx": { "q4": 1048576 } }), "q4", Some(1048576), None), Some(1048576));
        assert_eq!(ctx_label(40960), "40K");
        assert_eq!(ctx_label(524288), "512K");
        assert_eq!(bobs_pick("qwen3.6-35b-a3b"), 262144);
        assert_eq!(bobs_pick("qwen3.6-35b-a3b-q3"), 131072);
        assert_eq!(bobs_pick("qwen3-4b"), 32768);
        let cfg = json!({ "brainCtxStretch": true, "brainCtx": { "a": 524288, "b": 65536, "c": 1048576, "d": 1000 } });
        assert_eq!(picked_ctx(&cfg, "a", Some(262144), Some(1048576)), Some(524288));
        assert_eq!(picked_ctx(&cfg, "a", Some(262144), None), None);
        assert_eq!(picked_ctx(&cfg, "a", None, Some(1048576)), None);
        assert_eq!(picked_ctx(&cfg, "b", Some(32768), Some(131072)), Some(65536));
        assert_eq!(picked_ctx(&cfg, "b", None, None), Some(65536));
        assert_eq!(picked_ctx(&cfg, "d", None, None), None);
        assert_eq!(slug_of("qwen3.6-35b-a3b"), "qwen3-6-35b-a3b");
        assert_eq!(slug_of("..."), "lab-brain");
        assert!(ctx_guide(None, 32768, true, None).starts_with("The trained length"));
        assert!(ctx_guide(Some(262144), 262144, false, Some(1048576)).contains("reaches 1M"));
    }

    #[test]
    fn the_automatic_size_fits_the_card_and_the_free_ram() {
        // Qwen3.6 35B at Q4 and its chat memory at 8 bits.
        let f = |file: f64, experts: bool, card: f64, ram: f64| Fit { file: file * GIB, per_token: 10240, experts, card: card * GIB, ram: ram * GIB, big_steps: true };
        let kv = |c: u64| c as f64 * 10240.0 * 34.0 / 32.0;
        let auto = |x: Fit| auto_ctx(&x, 262144, &kv);
        // The PC it was measured on: about 21.5 GB free before the load, less the 2.9 GB margin.
        assert_eq!(auto(f(20.8, true, 16.0, 18.6)), 32768);
        // 64 GB of RAM has room for all of it, and a size in between gets a size in between.
        assert_eq!(auto(f(20.8, true, 16.0, 50.0)), 262144);
        assert_eq!(auto(f(20.8, true, 16.0, 24.0)), 131072);
        // A model that is whole on the card takes RAM only for the mask.
        assert_eq!(auto(f(5.0, false, 16.0, 8.0)), 262144);
        // No card: everything is in RAM.
        assert_eq!(auto(f(5.0, false, 0.0, 8.0)), 65536);
        // Never more than asked, and never under the floor.
        assert_eq!(auto_ctx(&f(5.0, false, 16.0, 50.0), 65536, &kv), 65536);
        assert_eq!(auto(f(60.0, true, 8.0, -3.0)), AUTO_MIN);
    }

    #[test]
    fn an_automatic_size_is_capped_and_a_picked_one_is_not() {
        let m = "qwen3.6-35b-a3b";
        let mut cfg = json!({ "session": "normal", "models": { "bob": m }, "autoCtx": { m: 65536 } });
        assert_eq!(crate::status::model_for(&cfg, "bob").2, Some(65536));
        assert_eq!(crate::agent::flow::low_ctx_for(&cfg, m), 65536);
        cfg["sessionCtx"] = json!({ "normal": 131072 });
        assert_eq!(crate::status::model_for(&cfg, "bob").2, Some(131072));
        assert_eq!(crate::agent::flow::low_ctx_for(&cfg, m), 131072);
        assert_eq!(auto_cap(&cfg, "another", 262144), 262144);
    }

    #[test]
    fn a_split_file_counts_every_part() {
        let names = |f: &str| file_parts(Path::new(f)).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names("/m/A-00001-of-00003.gguf"), ["A-00001-of-00003.gguf", "A-00002-of-00003.gguf", "A-00003-of-00003.gguf"]);
        assert_eq!(names("/m/A.gguf"), ["A.gguf"]);
    }

    #[test]
    fn a_profile_says_why_it_no_longer_fits() {
        let now = json!({ "os": "linux", "cardGB": 16, "ramGB": 31.2, "sharedGraphics": false, "be": 46 });
        assert_eq!(pc_changed(None, &now), "no profile");
        assert_eq!(pc_changed(Some(&json!({ "be": 43 })), &now), "it was made with Brain Engine 43 and this is 46");
        assert_eq!(pc_changed(Some(&json!({ "be": 46, "cardGB": 8 })), &now), "it was made on a 8 GB card and this one has 16 GB");
        assert_eq!(pc_changed(Some(&json!({ "be": 46, "cardGB": 16, "ramGB": 64 })), &now), "it was made with 64 GB of RAM and this computer has 31.2 GB");
        assert_eq!(pc_changed(Some(&json!({ "be": 46, "cardGB": 16.2, "ramGB": 31, "sharedGraphics": true })), &now), "the graphics changed");
        assert_eq!(pc_changed(Some(&json!({ "be": 46, "cardGB": 16.2, "ramGB": 31 })), &now), "");
        let none = json!({ "be": 0 });
        assert_eq!(pc_changed(Some(&json!({})), &none), "it was made with Brain Engine ? and this is not Brain Engine");
    }
}
