// Voice: hearing (stt.js, hearing.js), speaking (tts.js), Talk with Bob (talk.js) and the voice samples in Settings
// (voice-samples.js, voice-routes.js).
//
// Read routes (group "voice", can switch on now: Node reads the same files on each call): GET /api/talk and
// GET /api/voice/samples.
//
// The POST routes (/api/transcribe, /api/speak, /api/talk/hear, /api/talk/say, /api/voice/sample) take a recording
// or give back a sound file, and start programs: whisper.cpp's whisper-cli, Piper, a Python worker for Kokoro or
// Chatterbox, Bob's own engine with a brain that hears, or (opt-in) Ollama, an OpenAI-style address or xAI. What each
// one is started with or sent is built here and checked byte for byte against Node's (tests/voice_args.rs); the
// routes stay Node's until the front door carries raw bodies (PORT.md, "Voice").

use crate::config::{self, Machine};
use crate::js::{self, at, get, truthy};
use crate::{models, setup, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn tables() -> &'static Value {
    static T: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut v: Value = serde_json::from_str(include_str!("../data/rest-tables.json")).expect("rest-tables.json is valid");
        js::normalize(&mut v);
        v
    })
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn agent_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(s(cfg, "agentDir"))
}
fn inn_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(s(cfg, "innDir"))
}
/// A truthy setting as text, or None.
fn set_str(v: Option<&Value>) -> Option<String> {
    truthy(v).then(|| js::string(v))
}

// ---------------------------------------------------------------- talk.js

pub const XAI_KEY: &str = "XAI_API_KEY";
pub const XAI_STT: &str = "https://api.x.ai/v1/stt";
pub const XAI_TTS: &str = "https://api.x.ai/v1/tts";

fn xai_voices() -> &'static Value {
    &config::tables()["xaiVoices"]
}

pub fn clean_cloud(v: Option<&Value>) -> &'static str {
    if v.and_then(Value::as_str) == Some("xai") {
        "xai"
    } else {
        "off"
    }
}

pub fn clean_cloud_voice(v: Option<&Value>) -> String {
    let id = v.and_then(Value::as_str).unwrap_or("");
    let known = xai_voices().as_array().is_some_and(|a| a.iter().any(|p| p[0].as_str() == Some(id) && !id.is_empty()));
    if known {
        id.to_string()
    } else {
        "eve".into()
    }
}

/// talkWay: 'xai' only with the switch on and a key found.
pub fn talk_way(cfg: &Value, m: &Machine) -> &'static str {
    if clean_cloud(cfg.get("talkCloud")) == "xai" && config::key_saved(cfg, m, XAI_KEY) {
        "xai"
    } else {
        "own"
    }
}

/// talkView: what Settings and the chat window see. Never the key itself.
pub fn talk_view(cfg: &Value, m: &Machine) -> Value {
    json!({
        "talkWithBob": cfg.get("talkWithBob") == Some(&json!(true)),
        "talkCloud": clean_cloud(cfg.get("talkCloud")),
        "talkCloudVoice": clean_cloud_voice(cfg.get("talkCloudVoice")),
        "talkKeyFound": config::key_saved(cfg, m, XAI_KEY),
        "talkWay": talk_way(cfg, m),
        "xaiVoices": xai_voices().clone(),
    })
}

// ---------------------------------------------------------------- voice-samples.js

pub const SAMPLE_LINE: &str = "Hello. This is how replies will sound when they are read aloud.";
pub const PIPER_SAMPLES_PAGE: &str = "https://rhasspy.github.io/piper-samples/";
pub const KOKORO_VOICES_PAGE: &str = "https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md";
const AUDIO: [&str; 3] = [".mp3", ".ogg", ".wav"];

fn kokoro_voices() -> Vec<(String, String)> {
    config::tables()["kokoroVoices"].as_array().map(|a| a.iter().map(|p| (js::string(p.get(0)), js::string(p.get(1)))).collect()).unwrap_or_default()
}
pub fn default_kokoro_voice() -> String {
    js::string(config::tables().get("kokoroDefault"))
}

pub fn cache_dir(cfg: &Value) -> PathBuf {
    match set_str(cfg.get("dataDir")) {
        Some(d) => PathBuf::from(d).join("voice-samples"),
        None => inn_dir(cfg).join("bob").join("voice-samples"),
    }
}
pub fn cache_file(cfg: &Value, engine: &str, voice: &str) -> PathBuf {
    cache_dir(cfg).join(format!("{engine}-{voice}.wav"))
}
/// The samples shipped with Bob: cfg.voiceSamplesDir, else public/voice-samples beside Bob's program files.
pub fn bundled_dir(cfg: &Value, m: &Machine) -> PathBuf {
    set_str(cfg.get("voiceSamplesDir")).map(PathBuf::from).unwrap_or_else(|| m.app_dir.join("public").join("voice-samples"))
}
fn bundled_file(cfg: &Value, m: &Machine, engine: &str, voice: &str) -> Option<PathBuf> {
    AUDIO.iter().map(|ext| bundled_dir(cfg, m).join(format!("{engine}-{voice}{ext}"))).find(|f| js::exists(f))
}

/// tts.js piperExe.
pub fn piper_exe(cfg: &Value, m: &Machine) -> PathBuf {
    set_str(at(cfg, &["tts", "exe"])).map(PathBuf::from).unwrap_or_else(|| agent_dir(cfg).join("piper").join(m.exe_name("piper")))
}

/// piperOfficial: Piper's sample page keeps one clip per voice, laid out like the voice files on Hugging Face.
pub fn piper_official(entry: &Value) -> String {
    let url = js::concat_list(get(entry, "files")).iter().map(|f| js::string(get(f, "url"))).find(|u| u.ends_with(".onnx")).unwrap_or_default();
    // piper-voices/resolve/<rev>/<ll>/<ll_CC>/<name>/<quality>/
    let Some(i) = url.find("piper-voices/resolve/") else { return String::new() };
    let rest = &url[i + "piper-voices/resolve/".len()..];
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() < 6 {
        return String::new();
    }
    let (rev, lang, loc, name, quality) = (parts[0], parts[1], parts[2], parts[3], parts[4]);
    let ok_rev = !rev.is_empty() && rev.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-');
    let ok_lang = lang.len() == 2 && lang.chars().all(|c| c.is_ascii_lowercase());
    let lb = loc.as_bytes();
    let ok_loc = lb.len() == 5 && lb[0].is_ascii_lowercase() && lb[1].is_ascii_lowercase() && lb[2] == b'_' && lb[3].is_ascii_uppercase() && lb[4].is_ascii_uppercase();
    if !ok_rev || !ok_lang || !ok_loc || name.is_empty() || quality.is_empty() {
        return String::new();
    }
    format!("{PIPER_SAMPLES_PAGE}samples/{lang}/{loc}/{name}/{quality}/speaker_0.mp3")
}

/// voiceList: every voice Bob knows about, with how its sample would be found. Looks at files only.
pub fn voice_list(cfg: &Value, m: &Machine) -> Vec<Value> {
    let (kokoro_ready, chatter_ready) = setup::voices_ready(cfg, m);
    let cat = crate::catalog::current(cfg);
    let speech: Vec<Value> = js::concat_list(get(&cat, "models")).into_iter().filter(|x| s(x, "category") == "speech").collect();
    let scan = models::found(cfg);
    let mut out: Vec<Value> = Vec::new();
    let kok = speech.iter().find(|x| at(x, &["use", "tts", "provider"]).and_then(Value::as_str) == Some("kokoro"));
    let k_loc = kok.map(|k| models::locate(cfg, &scan, k)).unwrap_or_default();
    let k_files = truthy(k_loc.get("model")) && truthy(k_loc.get("voices"));
    let kok_on = kokoro_ready && k_files;
    for (id, label) in kokoro_voices() {
        let mut v = Map::new();
        v.insert("engine".into(), json!("kokoro"));
        v.insert("voice".into(), json!(id));
        v.insert("label".into(), json!(label));
        v.insert("installed".into(), json!(kok_on));
        v.insert("filesHere".into(), json!(k_files));
        if let Some(x) = k_loc.get("model") {
            v.insert("model".into(), x.clone());
        }
        if let Some(x) = k_loc.get("voices") {
            v.insert("voices".into(), x.clone());
        }
        v.insert("page".into(), json!(KOKORO_VOICES_PAGE));
        v.insert("source".into(), json!("Kokoro's voice list"));
        out.push(Value::Object(v));
    }
    let piper_here = js::exists(&piper_exe(cfg, m));
    for e in speech.iter().filter(|x| at(x, &["use", "tts", "provider"]).and_then(Value::as_str) == Some("piper")) {
        let loc = models::locate(cfg, &scan, e);
        let id = s(e, "id");
        let mut v = Map::new();
        v.insert("engine".into(), json!("piper"));
        v.insert("voice".into(), json!(id.strip_prefix("piper-").unwrap_or(id)));
        v.insert("label".into(), e.get("name").cloned().unwrap_or(Value::Null));
        v.insert("catalogId".into(), json!(id));
        v.insert("installed".into(), json!(piper_here && truthy(loc.get("model")) && truthy(loc.get("config"))));
        if let Some(x) = loc.get("model") {
            v.insert("model".into(), x.clone());
        }
        if let Some(x) = loc.get("config") {
            v.insert("config".into(), x.clone());
        }
        v.insert("official".into(), json!(piper_official(e)));
        v.insert("page".into(), json!(PIPER_SAMPLES_PAGE));
        v.insert("source".into(), json!("Piper's sample page (rhasspy.github.io)"));
        out.push(Value::Object(v));
    }
    let r = set_str(at(cfg, &["tts", "ref"])).map(PathBuf::from).unwrap_or_else(|| inn_dir(cfg).join("voices").join("bob.wav"));
    out.push(json!({
        "engine": "chatterbox", "voice": "bob", "label": "Chatterbox (copies voices\\bob.wav)", "installed": chatter_ready,
        "ref": if js::exists(&r) { js::ps(&r) } else { String::new() },
    }));
    for v in out.iter_mut() {
        let have = sample_state(cfg, m, v);
        v["have"] = json!(have);
    }
    out
}

fn mtime(p: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn fresh(cfg: &Value, v: &Value) -> bool {
    let f = cache_file(cfg, s(v, "engine"), s(v, "voice"));
    if !js::exists(&f) {
        return false;
    }
    // A Chatterbox sample is out of date once bob.wav changes.
    let r = s(v, "ref");
    if !r.is_empty() && mtime(Path::new(r)) > mtime(&f) {
        return false;
    }
    true
}

fn sample_state(cfg: &Value, m: &Machine, v: &Value) -> &'static str {
    if fresh(cfg, v) {
        "saved"
    } else if bundled_file(cfg, m, s(v, "engine"), s(v, "voice")).is_some() {
        "bundled"
    } else if truthy(v.get("installed")) {
        "make"
    } else if truthy(v.get("official")) {
        "online"
    } else {
        "none"
    }
}

/// publicView: what the window shows in the list (no file paths).
pub fn public_view(list: &[Value]) -> Vec<Value> {
    list.iter()
        .map(|v| {
            let or_empty = |k: &str| if truthy(v.get(k)) { v[k].clone() } else { json!("") };
            let mut o = Map::new();
            for k in ["engine", "voice", "label", "installed"] {
                if let Some(x) = v.get(k) {
                    o.insert(k.into(), x.clone());
                }
            }
            o.insert("filesHere".into(), json!(truthy(v.get("filesHere"))));
            if let Some(x) = v.get("have") {
                o.insert("have".into(), x.clone());
            }
            o.insert("official".into(), or_empty("official"));
            o.insert("page".into(), or_empty("page"));
            o.insert("source".into(), or_empty("source"));
            if let Some(x) = v.get("catalogId") {
                o.insert("catalogId".into(), x.clone());
            }
            Value::Object(o)
        })
        .collect()
}

/// Where sampleFor finds a sample without making one: { file, from } for a saved or shipped one, { online, ... } for
/// the publisher's own, { none, ... }, or None when it would be made now with the engine here.
pub fn sample_found(cfg: &Value, m: &Machine, engine: &str, voice: &str) -> Result<Option<Value>, String> {
    let safe = |x: &str| (1..=64).contains(&x.len()) && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !safe(engine) || !safe(voice) {
        return Err("No such voice.".into());
    }
    let list = voice_list(cfg, m);
    let Some(v) = list.iter().find(|x| s(x, "engine") == engine && s(x, "voice") == voice) else { return Err("No such voice.".into()) };
    if fresh(cfg, v) {
        return Ok(Some(json!({ "file": js::ps(&cache_file(cfg, engine, voice)), "from": "saved" })));
    }
    if let Some(f) = bundled_file(cfg, m, engine, voice) {
        return Ok(Some(json!({ "file": js::ps(&f), "from": "bundled" })));
    }
    if truthy(v.get("installed")) {
        return Ok(None);
    }
    if truthy(v.get("official")) {
        return Ok(Some(json!({ "online": v["official"], "page": v["page"], "source": v["source"] })));
    }
    Ok(Some(json!({ "none": true, "page": s(v, "page"), "source": s(v, "source") })))
}

/// The tts settings sampleFor makes a sample with, for a voice that is installed here.
pub fn sample_tts(cfg: &Value, v: &Value) -> Value {
    match s(v, "engine") {
        "kokoro" => json!({ "provider": "kokoro", "model": v.get("model"), "voices": v.get("voices"), "voice": v["voice"], "speed": 1 }),
        "piper" => {
            let mut o = json!({ "provider": "piper", "model": v.get("model"), "config": v.get("config"), "speed": 1 });
            if let Some(x) = at(cfg, &["tts", "exe"]) {
                o["exe"] = x.clone();
            }
            if let Some(x) = at(cfg, &["tts", "preArgs"]) {
                o["preArgs"] = x.clone();
            }
            o
        }
        _ => {
            let mut o = json!({ "provider": "chatterbox", "speed": 1 });
            if truthy(v.get("ref")) {
                o["ref"] = v["ref"].clone();
            }
            o
        }
    }
}

// ---------------------------------------------------------------- the read routes

/// GET /api/talk.
pub fn get_talk(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(talk_view(&b.cfg(), &b.machine))
}

/// GET /api/voice/samples.
pub fn get_samples(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    Reply::ok(json!({ "voices": public_view(&voice_list(&cfg, &b.machine)) }))
}

// ---------------------------------------------------------------- what the POSTs start (tts.js, stt.js, hearing.js)

/// One program as Node would start it: the program, its arguments, the environment keys Bob adds or changes, and what
/// is written to its input.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cmd {
    pub exe: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub stdin: String,
}

impl Cmd {
    pub fn to_json(&self) -> Value {
        json!({ "exe": self.exe, "args": self.args, "env": self.env, "stdin": self.stdin })
    }
}

/// One web request as Node would send it. A form is a list of (name, value) pairs in order, with a file part written
/// as "<file name>;<type>;<bytes>".
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ask {
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub json: Option<Value>,
    pub form: Vec<(String, String)>,
}

impl Ask {
    pub fn to_json(&self) -> Value {
        let mut o = json!({ "url": self.url, "headers": self.headers });
        if let Some(j) = &self.json {
            o["json"] = j.clone();
        }
        if !self.form.is_empty() {
            o["form"] = Value::Array(self.form.iter().map(|(k, v)| json!([k, v])).collect());
        }
        o
    }
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// speakable: plain words only, so code, links and markdown aren't read out as symbols.
pub fn speakable(text: &str) -> String {
    let mut t = String::new();
    // ```...``` (lazy, across lines) becomes " (code) ".
    let mut rest = text;
    while let Some(i) = rest.find("```") {
        match rest[i + 3..].find("```") {
            Some(j) => {
                t.push_str(&rest[..i]);
                t.push_str(" (code) ");
                rest = &rest[i + 3 + j + 3..];
            }
            None => break,
        }
    }
    t.push_str(rest);
    // `x` becomes x.
    let mut u = String::new();
    let mut rest = t.as_str();
    while let Some(i) = rest.find('`') {
        match rest[i + 1..].find('`') {
            Some(j) => {
                u.push_str(&rest[..i]);
                u.push_str(&rest[i + 1..i + 1 + j]);
                rest = &rest[i + 1 + j + 1..];
            }
            None => break,
        }
    }
    u.push_str(rest);
    // https?://\S+ becomes "a link".
    let mut w = String::new();
    let mut rest = u.as_str();
    loop {
        let hit = [rest.find("http://"), rest.find("https://")].into_iter().flatten().min();
        let Some(i) = hit else { break };
        let after = if rest[i..].starts_with("https://") { i + 8 } else { i + 7 };
        let end = rest[after..].char_indices().find(|(_, c)| js::is_js_space(*c)).map(|(k, _)| after + k).unwrap_or(rest.len());
        if end == after {
            // \S+ needs at least one character after the scheme.
            w.push_str(&rest[..after]);
            rest = &rest[after..];
            continue;
        }
        w.push_str(&rest[..i]);
        w.push_str("a link");
        rest = &rest[end..];
    }
    w.push_str(rest);
    let w: String = w.chars().filter(|c| !"*_#>|~".contains(*c)).collect();
    js::slice(js::trim(&js::squash_space(&w)), 1500)
}

/// tts.js netVoiceFor: the voice for another Bob's reply (A voice per Bob), or "".
pub fn net_voice_for(cfg: &Value, name: &str) -> String {
    let n = js::trim(name);
    if n.is_empty() || cfg.get("netVoices") != Some(&json!(true)) {
        return String::new();
    }
    let voices = kokoro_voices();
    if let Some(p) = at(cfg, &["netVoiceMap", n]).and_then(Value::as_str) {
        if !p.is_empty() && voices.iter().any(|(id, _)| id == p) {
            return p.to_string();
        }
    }
    let own = set_str(at(cfg, &["tts", "voice"])).unwrap_or_else(default_kokoro_voice);
    let list: Vec<String> = tables()["netVoices"].as_array().map(|a| a.iter().map(|x| js::string(Some(x))).filter(|v| *v != own).collect()).unwrap_or_default();
    let mut h: u32 = 2166136261;
    for c in n.to_lowercase().chars() {
        h ^= c as u32;
        h = h.wrapping_mul(16777619);
    }
    list.get(h as usize % list.len().max(1)).cloned().unwrap_or_default()
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().map(|x| js::string(Some(x))).collect()).unwrap_or_default()
}

/// The number as JavaScript's String() writes it.
fn num_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        other => js::num_text(js::number(other)),
    }
}

/// say() with Piper: the program, its arguments and the words on its input. `out` is the sound file it writes.
pub fn piper_cmd(cfg: &Value, m: &Machine, words: &str, out: &str) -> Cmd {
    let t = &cfg["tts"];
    let model = js::string(get(t, "model"));
    let conf = set_str(get(t, "config")).unwrap_or_else(|| format!("{model}.json"));
    let mut args = str_list(get(t, "preArgs"));
    args.extend(["--model".into(), model, "--config".into(), conf, "--output_file".into(), out.into()]);
    let speed = js::number(get(t, "speed"));
    if truthy(get(t, "speed")) && speed != 1.0 {
        args.push("--length_scale".into());
        args.push(js::num_text((1.0 / speed).clamp(0.5, 2.0)));
    }
    if js::is_integer(get(t, "speaker")) {
        args.push("--speaker".into());
        args.push(num_str(get(t, "speaker")));
    }
    Cmd { exe: js::ps(&piper_exe(cfg, m)), args, env: BTreeMap::new(), stdin: format!("{words}\n") }
}

/// audio.js voicePython.
pub fn voice_python(cfg: &Value, m: &Machine, which: &str) -> PathBuf {
    set_str(at(cfg, &["audio", "voicePython", which])).map(PathBuf::from).unwrap_or_else(|| setup::venv_python(m, &setup::workshop_dir(cfg).join(format!("venv-{which}"))))
}

/// The Python worker for Kokoro or Chatterbox (tts.js worker): kept while Bob talks, one job per line. `script_dir`
/// is Bob's unpacked app folder (unpackedDir), where audio/bob-voice.py ships.
pub fn voice_worker_cmd(cfg: &Value, m: &Machine, engine: &str, script_dir: &Path) -> Cmd {
    let own = at(cfg, &["audio", "voiceScript"]).filter(|v| truthy(Some(v)));
    let script = own.map(|v| js::string(Some(v))).unwrap_or_else(|| js::ps(&script_dir.join("audio").join("bob-voice.py")));
    let models = set_str(cfg.get("bobModelsDir")).map(PathBuf::from).unwrap_or_else(|| agent_dir(cfg).join("models"));
    let mut env = BTreeMap::new();
    env.insert("HF_HOME".into(), js::ps(&models.join("audio")));
    env.insert("PYTHONIOENCODING".into(), "utf-8".into());
    let args = if own.is_some() { vec![script] } else { vec!["-u".into(), script] };
    Cmd { exe: js::ps(&voice_python(cfg, m, engine)), args, env, stdin: String::new() }
}

/// One line for the worker (sayPython): what to say, where to write it, and the voice.
pub fn voice_job(cfg: &Value, engine: &str, words: &str, out: &str, id: &str, voice: &str) -> Value {
    let t = &cfg["tts"];
    let speed = if truthy(get(t, "speed")) { t["speed"].clone() } else { json!(1) };
    let mut job = json!({ "id": id, "engine": engine, "text": words, "out": out, "speed": speed });
    if engine == "kokoro" {
        let known = !voice.is_empty() && kokoro_voices().iter().any(|(v, _)| v == voice);
        let pick = if known { json!(voice) } else if truthy(get(t, "voice")) { t["voice"].clone() } else { json!(default_kokoro_voice()) };
        job["model"] = t.get("model").cloned().unwrap_or(Value::Null);
        job["voices"] = t.get("voices").cloned().unwrap_or(Value::Null);
        job["voice"] = pick;
    }
    if engine == "chatterbox" {
        let r = set_str(get(t, "ref")).map(PathBuf::from).unwrap_or_else(|| inn_dir(cfg).join("voices").join("bob.wav"));
        if js::exists(&r) {
            job["ref"] = json!(js::ps(&r));
        }
    }
    strip_null(job)
}

/// JSON.stringify leaves out undefined fields.
fn strip_null(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.retain(|_, x| !x.is_null());
    }
    v
}

/// The whisper.cpp hearing (viaWhisperCpp): whisper-cli on the recording saved at `wav`. Err is NO_EARS.
pub fn whisper_cmd(cfg: &Value, m: &Machine, wav: &str, cpus: usize) -> Result<Cmd, String> {
    let stt = &cfg["stt"];
    let exe = set_str(get(stt, "exe")).map(PathBuf::from).unwrap_or_else(|| agent_dir(cfg).join("whisper.cpp").join(m.exe_name("whisper-cli")));
    let model = js::string(get(stt, "model"));
    if !truthy(get(stt, "model")) || !js::exists(Path::new(&model)) {
        return Err(NO_EARS.into());
    }
    let mut args = str_list(get(stt, "preArgs"));
    let lang = set_str(get(stt, "language")).unwrap_or_else(|| "en".into());
    let threads = if truthy(get(stt, "threads")) { num_str(get(stt, "threads")) } else { cpus.min(8).to_string() };
    args.extend(["-m".into(), model, "-f".into(), wav.into(), "-l".into(), lang, "-nt".into(), "-np".into(), "-t".into(), threads]);
    if !truthy(get(stt, "gpu")) {
        args.push("-ng".into());
    }
    Ok(Cmd { exe: js::ps(&exe), args, env: BTreeMap::new(), stdin: String::new() })
}

/// Lightsmith speaks as software (AGENTS.md: plain, professional, no Bob flavour). Bob's words for the same messages,
/// beside Lightsmith's: the tests reword Bob's recordings with `reworded`, so every other byte still matches Node.
pub const BOB_WORDS: &[(&str, &str)] = &[
    ("I have no ears yet. Pick a \"Hearing you\" model in Get models (left menu).", NO_EARS),
    ("I'm not listening while Gaming mode is on, so your game keeps the processor. Turn Gaming off and I'll hear you again.", PAUSED_IN_GAMING),
    ("Bob's own voice isn't set up. Pick one in Settings, Brains (Senses and tools, Voice).", NO_VOICE),
    ("Hello, I'm Bob. This is how I'll sound when I read my replies out loud.", SAMPLE_LINE),
    ("Couldn't hear that (", "Couldn't transcribe that ("),
    ("Couldn't start my ears (", "Couldn't start built-in speech recognition ("),
    ("My ears stopped while loading", "Built-in speech recognition stopped while loading"),
    ("My ears took too long to load.", "Built-in speech recognition took too long to load."),
    ("(my engine said ", "(the engine returned "),
    ("The xAI key can only be saved on this replicant matrix itself.", "The xAI key can only be saved on this computer."),
    ("Only on this replicant matrix itself.", "This can only be done on this computer."),
];
pub const NO_VOICE: &str = "Built-in voice isn't set up. Pick a voice in Settings, Voice.";

/// Bob's message in Lightsmith's words (BOB_WORDS).
pub fn reworded(s: &str) -> String {
    BOB_WORDS.iter().fold(s.to_string(), |t, (bob, ours)| t.replace(bob, ours))
}

/// Every text in a recorded answer of Bob's in Lightsmith's words.
pub fn reworded_value(v: &Value) -> Value {
    match v {
        Value::String(t) => Value::String(reworded(t)),
        Value::Array(a) => Value::Array(a.iter().map(reworded_value).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), reworded_value(x))).collect()),
        x => x.clone(),
    }
}

pub const NO_EARS: &str = "Speech recognition isn't set up. Pick a Hearing you model on the Models page.";
const PROMPT: &str = "Transcribe this audio exactly as spoken, in English. Reply with only the spoken words, no quotes, no notes. If nothing is said, reply with nothing.";
const HEAR_PROMPT: &str = "Transcribe this audio exactly as spoken. Reply with only the spoken words, no quotes, no notes. If nothing is said, reply with nothing.";
pub const HEAR_MODEL: &str = "gemma4-e4b";
pub const HEAR_CTX: u32 = 4096;
pub const PAUSED_IN_GAMING: &str = "Speech recognition is paused while Gaming mode is on, so the game keeps the processor. Turn Gaming mode off to use it.";

/// What whisper-cli printed, as the words heard: [timings] dropped, spaces squashed, then clean().
pub fn whisper_words(out: &str) -> String {
    let mut t = String::new();
    let mut rest = out;
    while let Some(i) = rest.find('[') {
        match rest[i..].find(']') {
            Some(j) => {
                t.push_str(&rest[..i]);
                t.push(' ');
                rest = &rest[i + j + 1..];
            }
            None => break,
        }
    }
    t.push_str(rest);
    clean(&js::squash_space(&t))
}

/// stt.js clean: quotes around the words and a "(silence)" line go.
pub fn clean(s: &str) -> String {
    let q = |c: char| matches!(c, '"' | '\'' | '\u{201c}' | '\u{201d}');
    let t = js::trim(s).trim_start_matches(q).trim_end_matches(q);
    let low = t.to_lowercase();
    let t = if ["(silence)", "(no speech)", "(nothing)"].contains(&low.as_str()) { "" } else { t };
    js::trim(t).to_string()
}

/// The way Bob hears on this PC (stt.js sttProvider).
pub fn stt_provider(cfg: &Value, m: &Machine) -> String {
    setup::stt_provider(cfg, m)
}

/// Ollama's hearing (viaOllama): the body for <ollama>/api/chat.
pub fn ollama_hear(cfg: &Value, wav: &[u8]) -> Result<Ask, String> {
    let on = cfg.get("useOllama") == Some(&json!(true)) || cfg.get("engine") == Some(&json!("ollama"));
    let url = if on { models::ollama_url(cfg) } else { String::new() };
    if url.is_empty() {
        return Err(NO_EARS.into());
    }
    let stt = &cfg["stt"];
    let field = set_str(get(stt, "audioField")).unwrap_or_else(|| "images".into());
    let mut msg = json!({ "role": "user", "content": PROMPT });
    msg[field] = json!([base64(wav)]);
    let mut options = json!({ "temperature": 0 });
    if get(stt, "cpuOnly") != Some(&json!(false)) {
        options["num_gpu"] = json!(0);
    }
    let body = json!({
        "model": set_str(get(stt, "model")).unwrap_or_else(|| "gemma4:e4b".into()),
        "messages": [msg], "stream": false,
        "keep_alive": if truthy(get(stt, "keepAlive")) { stt["keepAlive"].clone() } else { json!("10m") },
        "options": options,
    });
    let mut headers = BTreeMap::new();
    headers.insert("content-type".into(), "application/json".into());
    Ok(Ask { url: format!("{url}/api/chat"), headers, json: Some(body), form: vec![] })
}

/// An OpenAI-style address written into config.json (viaHttp). The key comes from stt.apiKey or the environment key
/// stt.apiKeyEnv names.
pub fn http_hear(cfg: &Value, m: &Machine, wav: &[u8]) -> Result<Ask, String> {
    let stt = &cfg["stt"];
    if !truthy(get(stt, "url")) {
        return Err("Voice input needs stt.url in config.json.".into());
    }
    let key = set_str(get(stt, "apiKey")).or_else(|| set_str(get(stt, "apiKeyEnv")).and_then(|k| m.env(&k).map(String::from))).unwrap_or_default();
    let mut headers = BTreeMap::new();
    if !key.is_empty() {
        headers.insert("authorization".into(), format!("Bearer {key}"));
    }
    let mut form = vec![("file".to_string(), format!("speech.wav;audio/wav;{}", wav.len()))];
    if truthy(get(stt, "model")) {
        form.push(("model".into(), js::string(get(stt, "model"))));
    }
    form.push(("language".into(), set_str(get(stt, "language")).unwrap_or_else(|| "en".into())));
    Ok(Ask { url: js::string(get(stt, "url")), headers, json: None, form })
}

/// xAI's hearing: a WAV in, the words out (the file goes last, as xAI wants).
pub fn xai_hear(wav: &[u8], key: &str, language: &str) -> Ask {
    let mut headers = BTreeMap::new();
    headers.insert("authorization".into(), format!("Bearer {key}"));
    let lang = if language.is_empty() { "en" } else { language };
    Ask { url: XAI_STT.into(), headers, json: None, form: vec![("language".into(), lang.into()), ("file".into(), format!("speech.wav;audio/wav;{}", wav.len()))] }
}

/// xAI's voice: words in, a WAV out. Err when there is nothing to say.
pub fn xai_say(text: &str, key: &str, voice: Option<&Value>, language: &str) -> Result<Ask, String> {
    let words = js::slice(js::trim(text), 2000);
    if words.is_empty() {
        return Err("Nothing to say.".into());
    }
    let mut headers = BTreeMap::new();
    headers.insert("authorization".into(), format!("Bearer {key}"));
    headers.insert("content-type".into(), "application/json".into());
    let lang = if language.is_empty() { "en" } else { language };
    let body = json!({ "text": words, "voice_id": clean_cloud_voice(voice), "language": lang, "output_format": { "codec": "wav", "sample_rate": 24000 } });
    Ok(Ask { url: XAI_TTS.into(), headers, json: Some(body), form: vec![] })
}

/// hearing.js hearThreads: half the processor, at least 2, at most 8.
pub fn hear_threads(cpus: usize) -> usize {
    let c = if cpus == 0 { 4 } else { cpus };
    (c / 2).clamp(2, 8)
}

/// hearing.js: Bob's own ears, a small llama-server on the processor with the brain that hears. Its port is
/// llamacpp.hearPort, else the chat engine's port plus 3.
pub fn ears_cmd(cfg: &Value, m: &Machine, gguf: &str, mmproj: &str, cpus: usize) -> Cmd {
    let lc = &cfg["llamacpp"];
    let port = ears_port(cfg);
    let exe = set_str(get(lc, "exe")).map(PathBuf::from).unwrap_or_else(|| agent_dir(cfg).join("llama.cpp").join(m.exe_name("llama-server")));
    let threads = if truthy(at(cfg, &["stt", "threads"])) { num_str(at(cfg, &["stt", "threads"])) } else { hear_threads(cpus).to_string() };
    let mut args = str_list(get(lc, "preArgs"));
    args.extend(
        ["-m", gguf, "--mmproj", mmproj, "--no-mmproj-offload", "--host", "127.0.0.1", "--port", &port, "-c", &HEAR_CTX.to_string(), "-ngl", "0", "-t", &threads, "-np", "1"]
            .iter()
            .map(|x| x.to_string()),
    );
    let mut env = BTreeMap::new();
    env.insert("CUDA_VISIBLE_DEVICES".into(), "-1".into());
    // engine-blocked.js libDirEnv: on Linux the engine's own folder goes first in LD_LIBRARY_PATH.
    if ["linux", "android", "freebsd"].contains(&m.platform.as_str()) {
        let dir = js::ps(exe.parent().unwrap_or(Path::new("")));
        let old = m.env("LD_LIBRARY_PATH").unwrap_or("");
        if !dir.is_empty() && dir != "." && !old.split(':').any(|d| d == dir) {
            env.insert("LD_LIBRARY_PATH".into(), if old.is_empty() { dir } else { format!("{dir}:{old}") });
        }
    }
    Cmd { exe: js::ps(&exe), args, env, stdin: String::new() }
}

/// The ears' port: llamacpp.hearPort, else the chat engine's port plus 3.
pub fn ears_port(cfg: &Value) -> String {
    let lc = &cfg["llamacpp"];
    if truthy(get(lc, "hearPort")) {
        num_str(get(lc, "hearPort"))
    } else {
        js::num_text((if truthy(get(lc, "port")) { js::number(get(lc, "port")) } else { 8091.0 }) + 3.0)
    }
}

/// The request to Bob's own ears once they are up. Node gives it 90 seconds in all; Lightsmith's rule for brain calls
/// is a connect timeout only, with /health asked before the ears are called lost (deliberate difference).
pub fn ears_ask(cfg: &Value, wav: &[u8], language: &str) -> Ask {
    let mut headers = BTreeMap::new();
    headers.insert("content-type".into(), "application/json".into());
    Ask { url: format!("http://127.0.0.1:{}/v1/chat/completions", ears_port(cfg)), headers, json: Some(hear_body(wav, language)), form: vec![] }
}

/// hearing.js hearBody: one WAV as OpenAI-style input_audio, with the words asked for.
pub fn hear_body(wav: &[u8], language: &str) -> Value {
    let text = if !language.is_empty() && language != "en" { format!("{HEAR_PROMPT} The language is {language}.") } else { format!("{HEAR_PROMPT} The language is English.") };
    json!({
        "messages": [{ "role": "user", "content": [
            { "type": "text", "text": text },
            { "type": "input_audio", "input_audio": { "data": base64(wav), "format": "wav" } }
        ] }],
        "temperature": 0, "max_tokens": 512, "stream": false, "chat_template_kwargs": { "enable_thinking": false }
    })
}

// ---------------------------------------------------------------- one hearing, one saying

/// How one recording is heard (stt.js transcribe), in Node's order: an address from config.json, then the Gaming
/// pause, then whisper.cpp, Ollama, or Bob's own ears.
#[derive(Debug, Clone, PartialEq)]
pub enum HearPlan {
    /// whisper-cli on the recording saved at the path given.
    Whisper(Cmd),
    /// One web request (Ollama, or an OpenAI-style address).
    Web(Ask),
    /// Bob's own engine with the brain that hears: which brain, and the language.
    Ears { model: String, language: String },
}

pub fn hear_plan(cfg: &Value, m: &Machine, wav: &[u8], tmp_wav: &str, cpus: usize) -> Result<HearPlan, String> {
    let stt = &cfg["stt"];
    let provider = stt_provider(cfg, m);
    if provider == "http" {
        return http_hear(cfg, m, wav).map(HearPlan::Web);
    }
    if cfg.get("session").and_then(Value::as_str) == Some("light") {
        return Err(PAUSED_IN_GAMING.into());
    }
    match provider.as_str() {
        "whispercpp" => whisper_cmd(cfg, m, tmp_wav, cpus).map(HearPlan::Whisper),
        "ollama" => ollama_hear(cfg, wav).map(HearPlan::Web),
        _ => {
            let model = if s(stt, "provider") == "brainengine" && truthy(get(stt, "model")) { js::string(get(stt, "model")) } else { HEAR_MODEL.into() };
            Ok(HearPlan::Ears { model, language: set_str(get(stt, "language")).unwrap_or_else(|| "en".into()) })
        }
    }
}

/// How one reply is read aloud (tts.js say).
#[derive(Debug, Clone, PartialEq)]
pub enum SayPlan {
    /// Piper writes the sound file named in its arguments.
    Piper(Cmd),
    /// The Kokoro or Chatterbox worker (started once and kept), and the job line sent to it.
    Worker { cmd: Cmd, job: Value },
}

/// `out` is the sound file the program writes, `id` the job's id; `script_dir` is where Bob's audio/bob-voice.py is.
pub fn say_plan(cfg: &Value, m: &Machine, text: &str, voice: &str, out: &str, id: &str, script_dir: &Path) -> Result<SayPlan, String> {
    if !setup::tts_ready(cfg, m) {
        return Err(NO_VOICE.into());
    }
    let words = speakable(text);
    if words.is_empty() {
        return Err("Nothing to say.".into());
    }
    let engine = at(cfg, &["tts", "provider"]).and_then(Value::as_str).unwrap_or("");
    if engine == "kokoro" || engine == "chatterbox" {
        return Ok(SayPlan::Worker { cmd: voice_worker_cmd(cfg, m, engine, script_dir), job: voice_job(cfg, engine, &words, out, id, voice) });
    }
    Ok(SayPlan::Piper(piper_cmd(cfg, m, &words, out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_node() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0xff, 0xfe, 0x00, 0x10]), "//4AEA==");
    }

    #[test]
    fn clean_and_whisper_words() {
        assert_eq!(clean("  \"Hello there.\"  "), "Hello there.");
        assert_eq!(clean("(Silence)"), "");
        assert_eq!(whisper_words("[00:00.000 --> 00:02.000]  hello\n  world [BLANK_AUDIO]"), "hello world");
    }

    #[test]
    fn hear_threads_follow_node() {
        assert_eq!(hear_threads(0), 2);
        assert_eq!(hear_threads(2), 2);
        assert_eq!(hear_threads(12), 6);
        assert_eq!(hear_threads(64), 8);
    }
}
