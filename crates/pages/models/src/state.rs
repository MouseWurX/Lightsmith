//! What the Models page knows, with no drawing: the brain's answers (GET /api/models, /api/roles, /api/hardware) read
//! into plain rows, the fit of each model to this computer, and the calls each button makes. Pure functions, so the
//! tests run them on recorded answers.
//!
//! Wording is the page's own. The brain's answers still carry Bob's names and prose (role labels such as "Bob's
//! voice", category blurbs with emoji); the page shows its own labels for every role and category it knows and only
//! falls back to the brain's label for one it doesn't.
use crate::safety;
use serde_json::{json, Value};

fn f(v: &Value, k: &str) -> f32 { v.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32 }
fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(Value::as_str).unwrap_or("") }
fn strs(v: &Value, k: &str) -> Vec<String> { v.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() }

/// This computer, from GET /api/hardware.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hardware {
    /// The brain's one-line description ("Ryzen 7 9800X3D · RTX 5070 Ti 16 GB · 32 GB RAM").
    pub spec: String,
    /// Memory on a separate graphics card; 0 with none (or a built-in one).
    pub vram_gb: f32,
    pub ram_gb: f32,
}

impl Hardware {
    pub fn read(hw: &Value) -> Self {
        let integrated = hw.get("integrated").and_then(Value::as_bool).unwrap_or(false);
        Hardware { spec: s(hw, "spec").to_string(), vram_gb: if integrated { 0.0 } else { f(hw, "vramGB") }, ram_gb: f(hw, "ramGB") }
    }
}

/// How a model fits this computer. An estimate from the catalog's memory figure; unproven in our lab for every
/// model, as we have yet to test them all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// Fits in graphics memory (or, with no card, in half the system memory).
    Fits,
    /// Runs with part of it in system memory: slower.
    Partly,
    TooLarge,
    /// The hardware or the model's size isn't known.
    Unknown,
}

/// Memory a model needs to run: the catalog's figure, or its file size plus a tenth for the context. A model whose
/// lookup table stays on the drive says how much of its size is held in memory ("heldGB").
pub fn need_gb(m: &Value) -> f32 {
    let held = f(m, "heldGB");
    f(m, "vramGB").max(if held > 0.0 { held } else { f(m, "sizeGB") } * 1.1)
}

pub fn fit(need: f32, hw: &Hardware) -> Fit {
    if need <= 0.0 || (hw.vram_gb <= 0.0 && hw.ram_gb <= 0.0) { return Fit::Unknown; }
    // With no graphics card, a model shares system memory with everything else: half of it is the room.
    let room = if hw.vram_gb > 0.0 { hw.vram_gb } else { hw.ram_gb / 2.0 };
    let spill = if hw.vram_gb > 0.0 { hw.vram_gb + hw.ram_gb / 2.0 } else { hw.ram_gb * 0.75 };
    if need <= room { Fit::Fits } else if need <= spill { Fit::Partly } else { Fit::TooLarge }
}

/// Whether a model's files are here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Have { Installed, Partial, Missing }

/// One model, from the catalog or added from a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub family: String,
    pub category: String,
    pub size_gb: f32,
    pub need_gb: f32,
    pub license: String,
    /// "2026-03-31", or empty.
    pub published: String,
    pub recommended: bool,
    pub have: Have,
    /// Added by you from a file on this computer (not in the catalog).
    pub own: bool,
    pub own_file: String,
    pub can_download: bool,
    /// Why it is listed but can't be downloaded yet ("notYet"), or empty.
    pub not_yet: String,
    /// Why a download needs a Hugging Face sign-in first, when it does.
    pub sign_in: Option<String>,
    /// Roles the catalog offers it for (brain job ids).
    pub jobs: Vec<String>,
    /// Where its files are, for "Show in folder".
    pub path: String,
}

impl Model {
    pub fn read(m: &Value) -> Self {
        let st = m.get("status").cloned().unwrap_or(Value::Null);
        let have = match s(&st, "state") { "installed" => Have::Installed, "partial" => Have::Partial, _ => Have::Missing };
        let path = st.get("located").and_then(Value::as_object).and_then(|o| o.values().find_map(Value::as_str)).unwrap_or("").to_string();
        let sign_in = (s(&st, "signIn") == "needed").then(|| {
            let why = s(&st, "signInWhy");
            if why.is_empty() { "Needs a Hugging Face token. Add it in Settings, Models.".to_string() } else { why.to_string() }
        });
        Model {
            id: s(m, "id").into(),
            name: s(m, "name").into(),
            family: s(m, "family").into(),
            category: s(m, "category").into(),
            size_gb: f(m, "sizeGB"),
            need_gb: need_gb(m),
            license: s(m, "license").into(),
            published: s(m, "published").into(),
            recommended: s(m, "pick") == "best",
            have,
            own: m.get("own").and_then(Value::as_bool).unwrap_or(false) || !s(m, "ownFile").is_empty(),
            own_file: s(m, "ownFile").into(),
            not_yet: s(m, "notYet").into(),
            can_download: st.get("canDownload").and_then(Value::as_bool).unwrap_or(false),
            sign_in,
            jobs: strs(m, "jobs"),
            path,
        }
    }

    /// The facts line under its name: family, size, licence, release month.
    pub fn facts(&self) -> String {
        let mut p: Vec<String> = Vec::new();
        if !self.family.is_empty() { p.push(self.family.clone()); }
        p.push(category_label(&self.category).to_string());
        if self.size_gb > 0.0 { p.push(gb(self.size_gb)); }
        if !self.license.is_empty() { p.push(self.license.clone()); }
        if let Some(d) = month(&self.published) { p.push(format!("Released {d}")); }
        p.retain(|x| !x.is_empty());
        p.join(" · ")
    }
}

/// A file the brain found in a model folder that is in no list yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Found { pub path: String, pub name: String, pub size_gb: f32, pub kind: String, pub folder_of: String }

/// One download, from GET /api/models "downloads" or the `downloads` event.
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub id: String,
    pub name: String,
    pub engine: bool,
    /// queued, downloading, paused, failed, done, cancelled.
    pub state: String,
    pub done: f64,
    pub total: f64,
    /// Bytes a second.
    pub rate: f64,
    pub eta: Option<f64>,
    pub error: String,
}

impl Download {
    pub fn read(d: &Value) -> Self {
        let n = |k: &str| d.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        Download {
            id: s(d, "id").into(),
            name: s(d, "name").into(),
            engine: s(d, "kind") == "engine",
            state: s(d, "state").into(),
            done: n("done"),
            total: n("total"),
            rate: n("rate"),
            eta: d.get("eta").and_then(Value::as_f64),
            error: s(d, "error").into(),
        }
    }
    pub fn open(&self) -> bool { matches!(self.state.as_str(), "queued" | "downloading" | "paused" | "failed") }
    pub fn fraction(&self) -> f32 { if self.total > 0.0 { (self.done / self.total).clamp(0.0, 1.0) as f32 } else { 0.0 } }
    /// "4.1 of 15.4 GB · 38 MB/s · about 5 min left", or the state in words.
    pub fn words(&self) -> String {
        match self.state.as_str() {
            "queued" => "Waiting to start".into(),
            "paused" if self.total > 0.0 => format!("Paused at {} of {}", gb(self.done as f32 / 1e9), gb(self.total as f32 / 1e9)),
            "paused" => "Not started yet. Select Resume to start it.".into(),
            "failed" if !self.error.is_empty() => format!("Failed: {}", self.error),
            "failed" => "Failed. Check your connection, then select Retry.".into(),
            "downloading" => {
                let mut p = vec![if self.total > 0.0 { format!("{} of {}", gb(self.done as f32 / 1e9), gb(self.total as f32 / 1e9)) } else { "Starting".into() }];
                if self.rate > 0.0 { p.push(format!("{:.0} MB/s", self.rate / 1e6)); }
                if let Some(e) = self.eta.filter(|e| *e > 0.0) { p.push(left(e)); }
                p.join(" · ")
            }
            "done" => "Downloaded".into(),
            "cancelled" => "Cancelled".into(),
            other => other.to_string(),
        }
    }
}

fn left(secs: f64) -> String {
    if secs < 90.0 { "under 2 min left".into() } else if secs < 3600.0 { format!("about {} min left", (secs / 60.0).round()) } else { format!("about {:.1} h left", secs / 3600.0) }
}

/// One role a model can fill, from GET /api/roles.
#[derive(Clone, Debug, PartialEq)]
pub struct Role {
    pub id: String,
    pub label: String,
    pub what: String,
    /// (value, label), the empty value first where the role may be left empty.
    pub options: Vec<(String, String)>,
    pub current: String,
}

/// The page's own name and one sentence for each role the brain knows. None for one it doesn't.
pub fn role_words(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "bob" => ("Default model", "Chat, planning and most tasks."),
        "tinker" => ("Coding", "Writes and fixes code."),
        "ledger" => ("Spreadsheets", "Data entry, tables and spreadsheets."),
        "scout" => ("Research", "Web research with sources."),
        "reviewer" => ("Review", "Checks code, plans and answers at high effort levels."),
        "painter" => ("Image prompts", "Writes the prompts for image and video generation."),
        "housekeeping" => ("Background upkeep", "Summarizes older chats and sorts projects while the app is idle."),
        "eyes" => ("Vision", "Reads images and screenshots you attach. Needs a model that accepts images."),
        "image" => ("Image generation", "Generates images."),
        "edit" => ("Image editing", "Keeps a character or scene consistent from a reference image."),
        "video" => ("Video generation", "Generates short video clips."),
        "voice" => ("Speech to text", "Turns your voice into text."),
        "speech" => ("Text to speech", "Reads replies aloud."),
        "music" => ("Music", "Composes songs and background music."),
        "sfx" => ("Sound effects", "Generates short sound effects."),
        "embed" => ("Embeddings", "Indexes your files and chats for search."),
        _ => return None,
    })
}

/// The page's own name for a catalog category.
pub fn category_label(id: &str) -> &str {
    match id {
        "chat" => "Chat",
        "coding" => "Coding",
        "vision" => "Vision",
        "ocr" => "Text recognition",
        "voice" => "Speech to text",
        "speech" => "Text to speech",
        "images" => "Image generation",
        "video" => "Video generation",
        "music" => "Music",
        "embed" => "Embeddings",
        "sfx" => "Sound effects",
        other => other,
    }
}

/// An option label in the page's words: the brain marks local files "(your own file)" or "(Bob's own brain)".
pub fn clean_label(l: &str) -> String {
    let Some(i) = l.rfind(" (") else { return l.to_string() };
    let tail = l[i..].to_lowercase();
    if tail.contains("bob") || tail.contains("brain") || tail.contains("your own") { format!("{} (local file)", &l[..i]) } else { l.to_string() }
}

/// Every role the brain lists, with its choices. Roles for language models may be left empty (the default model
/// does the work); the default model itself may not.
pub fn read_roles(r: &Value) -> Vec<Role> {
    let cur = r.get("current").cloned().unwrap_or(Value::Null);
    let mut out: Vec<Role> = Vec::new();
    let jobs: Vec<Value> = r.get("jobs").and_then(Value::as_array).cloned().unwrap_or_default();
    for j in &jobs {
        let id = s(j, "id").to_string();
        let kind = s(j, "kind");
        let (label, what) = role_words(&id).map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_else(|| (s(j, "label").to_string(), s(j, "what").to_string()));
        let mut options: Vec<(String, String)> = Vec::new();
        if id != "bob" { options.push((String::new(), if kind == "llm" { "Same as the default model".into() } else { "None".into() })); }
        for o in r.get("options").and_then(|o| o.get(kind)).and_then(Value::as_array).into_iter().flatten() {
            let v = s(o, "value").to_string();
            if !v.is_empty() && !options.iter().any(|x| x.0 == v) { options.push((v.clone(), clean_label(if s(o, "label").is_empty() { &v } else { s(o, "label") }))); }
        }
        let current = cur.get(&id).and_then(Value::as_str).unwrap_or("").to_string();
        if !current.is_empty() && !options.iter().any(|x| x.0 == current) { options.push((current.clone(), format!("{current} (not on this computer)"))); }
        out.push(Role { id, label, what, options, current });
    }
    // Embeddings have choices but no job entry in older brains.
    if !out.iter().any(|x| x.id == "embed") {
        if let Some(list) = r.get("options").and_then(|o| o.get("embed")).and_then(Value::as_array).filter(|l| !l.is_empty()) {
            let (label, what) = role_words("embed").unwrap();
            let options = list.iter().map(|o| (s(o, "value").to_string(), clean_label(s(o, "label")))).collect();
            out.push(Role { id: "embed".into(), label: label.into(), what: what.into(), options, current: cur.get("embed").and_then(Value::as_str).unwrap_or("").into() });
        }
    }
    out
}

/// One program models run on, from "engines" in GET /api/models.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub id: String,
    pub name: String,
    pub what: String,
    pub size_gb: f32,
    pub installed: bool,
    /// The installed version, or empty when it isn't recorded.
    pub version: String,
    /// The version kept from before the last update, for Go back.
    pub previous: String,
    /// Why it can't run on this computer, when it can't.
    pub unavailable: Option<String>,
    /// Lightsmith installed it in its own folder, so Remove deletes only that.
    pub own: bool,
    /// Newer builds can replace it and go back.
    pub can_swap: bool,
    /// Files an update still lacks; the old version stays in use until they are here.
    pub missing: String,
    /// Which version is not fetched again by itself, and why; or empty.
    pub held: String,
}

/// The page's own name and sentence for a program, by its id.
fn program_words(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "llamacpp" => ("llama.cpp", "Runs language models. Lamplight is built on it."),
        "brainengine" => ("Lamplight", "Runs language models. The default engine where it has a build."),
        "sdcpp" => ("stable-diffusion.cpp", "Creates and edits images and short video clips."),
        "whispercpp" => ("whisper.cpp", "Turns speech into text on the processor."),
        "piper" => ("Piper", "Reads replies aloud on the processor."),
        "audio" => ("Audio tools", "Creates music (ACE-Step 1.5) and sound effects (AudioLDM 2). Uses its own Python."),
        "model3d" => ("3D workshop", "Turns a picture into a textured 3D model (TRELLIS.2). Needs an NVIDIA graphics card. The nvdiffrast part is for non-commercial use, and DINOv3 comes under Meta's own licence."),
        "kokoro" => ("Kokoro voices", "Reads replies aloud with natural-sounding voices, on the processor."),
        "chatterbox" => ("Chatterbox voice", "Reads replies aloud and can copy a voice from a short recording. Uses the graphics card."),
        "uv" => ("uv", "Starts connected apps (MCP) that come as Python packages."),
        "ffmpeg" => ("FFmpeg", "Converts sound, video and WebP pictures."),
        "libreoffice" => ("LibreOffice", "Converts and edits documents, spreadsheets and slides."),
        "openscad" => ("OpenSCAD", "Creates exact 3D parts as STL files."),
        _ => return None,
    })
}

impl Program {
    pub fn read(e: &Value) -> Self {
        let id = s(e, "id");
        let (name, what) = program_words(id).unwrap_or((s(e, "name"), ""));
        Program {
            id: id.into(),
            name: name.into(),
            what: what.into(),
            size_gb: f(e, "sizeGB"),
            installed: e["installed"] == json!(true),
            version: s(e, "version").into(),
            previous: s(e, "previous").into(),
            unavailable: (e["available"] == json!(false)).then(|| "Not available on this computer.".to_string()),
            own: e["own"] == json!(true) && e["bundled"] != json!(true),
            can_swap: e["canSwap"] == json!(true),
            missing: s(&e["incomplete"], "what").into(),
            held: if e["blocked"].is_object() {
                let v = Some(s(&e["blocked"], "version")).filter(|v| !v.is_empty()).unwrap_or("The last version");
                if e["blocked"]["windows"] == json!(true) { format!("Windows blocked {v}, so it is not installed again automatically.") } else { format!("{v} was replaced by an earlier version, so it is not installed again automatically.") }
            } else { String::new() },
        }
    }

    /// The lines under its name.
    pub fn lines(&self) -> Vec<String> {
        let mut facts: Vec<String> = Vec::new();
        if self.installed { if !self.version.is_empty() { facts.push(format!("Version {}", self.version)); } }
        else if self.size_gb > 0.0 { facts.push(format!("About {}", gb(self.size_gb))); }
        if !self.previous.is_empty() { facts.push(format!("Previous version kept: {}", self.previous)); }
        let mut l = vec![self.what.clone(), facts.join(" · ")];
        if let Some(w) = &self.unavailable { l.push(w.clone()); }
        if !self.missing.is_empty() { l.push(format!("An update is waiting for {}. The current version stays in use until then.", self.missing)); }
        l.push(self.held.clone());
        l.retain(|x| !x.is_empty());
        l
    }
}

/// What a program's button sends: install the tested version, get the newest, finish an update that lacks files, go
/// back to the version before, or remove it.
pub fn program_call(what: &str, id: &str) -> Option<Call> {
    let get = |suffix: &str| Some(("/api/models/download", json!({ "ids": [format!("engine:{id}{suffix}")] })));
    match what {
        "install" => get(""),
        "update" => get("@newest"),
        "finish" => get("@missing"),
        "back" => Some(("/api/engines/back", json!({ "id": id }))),
        "uninstall" => Some(("/api/engines/remove", json!({ "id": id }))),
        _ => None,
    }
}

/// Everything GET /api/models says, read once per answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub models: Vec<Model>,
    pub found: Vec<Found>,
    pub downloads: Vec<Download>,
    /// Role id to model id, from "active.models".
    pub active: Vec<(String, String)>,
    /// The catalog's date ("2026-12-31").
    pub updated: String,
    /// The programs models run on (engines, voices, converters).
    pub programs: Vec<Program>,
    /// What the last search of the drives found, in words; empty before the first.
    pub drives: String,
    /// Catalog entries left out because a file comes from an uploader we never download from.
    pub blocked: usize,
}

impl Catalog {
    pub fn read(v: &Value) -> Self {
        let mut c = Catalog::default();
        for m in v.get("models").and_then(Value::as_array).into_iter().flatten() {
            if safety::entry_blocked(m) { c.blocked += 1; continue; }
            c.models.push(Model::read(m));
        }
        for x in v.get("extras").and_then(Value::as_array).into_iter().flatten() {
            let path = s(x, "path").to_string();
            if safety::blocked_uploader(&path) { continue; }
            c.found.push(Found { name: s(x, "name").into(), size_gb: f(x, "size") / 1e9, kind: s(x, "kind").into(), folder_of: s(x, "owner").into(), path });
        }
        c.downloads = v.get("downloads").and_then(Value::as_array).into_iter().flatten().map(Download::read).collect();
        if let Some(o) = v.get("active").and_then(|a| a.get("models")).and_then(Value::as_object) {
            c.active = o.iter().filter_map(|(k, v)| v.as_str().filter(|s| !s.is_empty()).map(|s| (k.clone(), s.to_string()))).collect();
        }
        c.updated = s(v, "updated").into();
        c.programs = v.get("engines").and_then(Value::as_array).into_iter().flatten().map(Program::read).collect();
        c.drives = s(v, "drivesText").into();
        c
    }

    pub fn model(&self, id: &str) -> Option<&Model> { self.models.iter().find(|m| m.id == id) }
    /// The open download of a program, whichever version it fetches.
    pub fn program_download(&self, id: &str) -> Option<&Download> {
        self.downloads.iter().find(|d| d.open() && d.id.strip_prefix("engine:").is_some_and(|e| e.split('@').next() == Some(id)))
    }
    pub fn download(&self, id: &str) -> Option<&Download> { self.downloads.iter().find(|d| d.id == id && d.open()) }
    pub fn open_downloads(&self) -> Vec<&Download> { self.downloads.iter().filter(|d| d.open()).collect() }
    /// Models here (installed or partly), your own files after the catalog's.
    pub fn here(&self) -> Vec<&Model> {
        let mut v: Vec<&Model> = self.models.iter().filter(|m| m.have != Have::Missing || m.own).collect();
        v.sort_by_key(|m| (m.own, m.name.to_lowercase()));
        v
    }
    /// The roles a model fills now, in the page's words.
    pub fn roles_of(&self, id: &str) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = self.active.iter().filter(|(_, m)| m == id).filter_map(|(r, _)| role_words(r).map(|w| w.0)).collect();
        v.dedup();
        v
    }
    /// Categories present in the catalog, in a fixed order.
    pub fn categories(&self) -> Vec<String> {
        let order = ["chat", "coding", "vision", "ocr", "voice", "speech", "images", "video", "music", "embed"];
        let mut v: Vec<String> = order.iter().filter(|c| self.models.iter().any(|m| m.category == **c)).map(|c| c.to_string()).collect();
        for m in &self.models { if !m.category.is_empty() && !v.contains(&m.category) { v.push(m.category.clone()); } }
        v
    }
    /// The catalog as the page lists it: models not here yet, filtered by category and search words, those that fit
    /// first, recommended ones first among equals, then the newest.
    pub fn browse(&self, category: &str, query: &str, hw: &Hardware) -> Vec<&Model> {
        let q = query.trim().to_lowercase();
        let mut v: Vec<&Model> = self.models.iter()
            .filter(|m| !m.own && m.have != Have::Installed)
            .filter(|m| category.is_empty() || m.category == category)
            .filter(|m| q.is_empty() || q.split_whitespace().all(|w| format!("{} {} {} {}", m.name, m.family, m.id, category_label(&m.category)).to_lowercase().contains(w)))
            .collect();
        v.sort_by(|a, b| fit(a.need_gb, hw).cmp(&fit(b.need_gb, hw)).then(b.recommended.cmp(&a.recommended)).then(b.published.cmp(&a.published)).then(a.name.cmp(&b.name)));
        v
    }
}

/// What a button sends to the brain: a route and a body.
pub type Call = (&'static str, Value);

/// Download one catalog model, with any engine it runs on that isn't here yet (as the first-run setup does).
pub fn download_call(id: &str, models: &Value) -> Call {
    let mut ids = lightsmith_page_settings::setup::engines_for(&[id.to_string()], models);
    ids.push(id.to_string());
    ("/api/models/download", json!({ "ids": ids }))
}

/// Pause, resume, cancel or retry one download.
pub fn download_action(what: &str, id: &str) -> Option<Call> {
    let route = match what { "pause" => "/api/models/pause", "resume" | "retry" => "/api/models/resume", "cancel" => "/api/models/cancel", _ => return None };
    Some((route, json!({ "id": id })))
}

/// Put a model in a role.
pub fn role_call(role: &str, value: &str) -> Call { ("/api/models/role", json!({ "job": role, "value": value })) }

/// Make a model the default (the brain also fills the roles its catalog entry names).
pub fn use_call(id: &str) -> Call { ("/api/models/use", json!({ "id": id })) }

/// Why a model file can't be added, before the brain is asked: a file from an uploader we never load from.
pub fn file_refused(path: &str) -> Option<String> {
    safety::blocked_uploader(path).then(|| "This file comes from a Hugging Face uploader that is blocked for shipping unsafe chat templates. It was not added.".into())
}

/// Add a model file to the list: (route, body) after the brain has looked inside it.
pub fn add_call(file: &str, name: &str) -> Call { ("/api/own-models", json!({ "gguf": file, "name": name.trim() })) }

/// Take a model you added off the list. The file stays where it is.
pub fn remove_own_call(id: &str) -> Call { ("/api/own-models/remove", json!({ "id": id })) }

/// "15.4 GB", "820 MB".
pub fn gb(x: f32) -> String {
    if x <= 0.0 { String::new() } else if x < 1.0 { format!("{:.0} MB", x * 1000.0) } else if x < 10.0 { format!("{x:.1} GB") } else { format!("{x:.0} GB") }
}

/// "2026-03-31" to "Mar 2026".
pub fn month(d: &str) -> Option<String> {
    let mut p = d.split('-');
    let (y, m) = (p.next()?, p.next()?.parse::<usize>().ok()?);
    let names = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    (y.len() == 4 && (1..=12).contains(&m)).then(|| format!("{} {}", names[m - 1], y))
}

/// The models behind each role set (the `sessionBrains` setting): (key, name, one sentence).
pub const SETS: [(&str, &str, &str); 5] = [
    ("small", "Quick model", "Short side jobs, and chat in the Art role set while images generate."),
    ("gaming", "Gaming model", "Runs in Gaming mode, small enough to leave the graphics card to the game."),
    ("coding", "Coding set model", "Does every job in the Coding role set."),
    ("office", "Office set model", "Does every job in the Office role set."),
    ("deep", "Deep reasoning model", "Takes the hardest questions at the highest effort level."),
];

/// The role-set rows, from GET /api/settings (`sessionBrains`) and the language models GET /api/roles offers. Their
/// ids are "set:<key>".
pub fn read_sets(settings: &Value, roles: &Value) -> Vec<Role> {
    let sb = settings.get("sessionBrains").cloned().unwrap_or(Value::Null);
    let llm: Vec<(String, String)> = roles.get("options").and_then(|o| o.get("llm")).and_then(Value::as_array).into_iter().flatten()
        .map(|o| (s(o, "value").to_string(), clean_label(if s(o, "label").is_empty() { s(o, "value") } else { s(o, "label") }))).filter(|o| !o.0.is_empty()).collect();
    SETS.iter().map(|(k, label, what)| {
        let current = sb.get(*k).and_then(Value::as_str).unwrap_or("").to_string();
        let mut options = vec![(String::new(), "Not set".to_string())];
        options.extend(llm.iter().cloned());
        if !current.is_empty() && !options.iter().any(|o| o.0 == current) { options.push((current.clone(), current.clone())); }
        Role { id: format!("set:{k}"), label: label.to_string(), what: what.to_string(), options, current }
    }).collect()
}

/// Save one role-set model: the whole `sessionBrains` setting with that one changed.
pub fn set_call(sets: &[Role], key: &str, value: &str) -> Call {
    let mut o = serde_json::Map::new();
    for r in sets {
        let k = r.id.trim_start_matches("set:");
        o.insert(k.to_string(), json!(if k == key { value } else { r.current.as_str() }));
    }
    ("/api/settings", json!({ "sessionBrains": o }))
}

/// One cloud brain as GET /api/cloud-brains lists it (crates/brain/src/cloud_brains.rs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CloudBrain {
    pub id: String,
    pub name: String,
    pub service: String,
    /// Where the chat goes, as one sentence.
    pub to: String,
    pub open: bool,
    pub licence: String,
    pub note: String,
    pub key_found: bool,
    pub key_name: String,
    pub in_use: bool,
}

/// The Cloud tab: whether the switch is on, and the brains.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cloud {
    pub on: bool,
    pub brains: Vec<CloudBrain>,
}

impl Cloud {
    pub fn read(v: &Value) -> Cloud {
        let s = |x: &Value, k: &str| x[k].as_str().unwrap_or("").to_string();
        let brains = v["brains"].as_array().into_iter().flatten().map(|b| CloudBrain {
            id: s(b, "id"), name: s(b, "name"), service: s(b, "service"), to: s(b, "to"), open: b["open"] == json!(true),
            licence: s(b, "licence"), note: s(b, "note"), key_found: b["keyFound"] == json!(true), key_name: s(b, "keyName"), in_use: b["inUse"] == json!(true),
        }).collect();
        Cloud { on: v["on"] == json!(true), brains }
    }
}

impl CloudBrain {
    /// The row's lines: where the chat goes, whether it can run privately, and the key.
    pub fn lines(&self) -> Vec<String> {
        let mut l = vec![format!("Sends your chats to {}", self.to)];
        l.push(if self.open { format!("Open model ({}): it can also run privately on your own hardware or rented server.", self.licence) } else { "Cloud only: there is no private way to run it.".into() });
        if !self.note.is_empty() { l.push(self.note.clone()); }
        if !self.key_found { l.push(format!("Needs your {} key ({}) in Settings, Keys.", self.service, self.key_name)); }
        l
    }
}

pub fn cloud_use_call(id: &str) -> Call { ("/api/cloud-brains/use", json!({ "id": id })) }
