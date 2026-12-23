// Lightsmith's first screens, built only from the components in widgets.rs: the settings window (one searchable list,
// 12 sections plus Advanced) and the first-run setup (8 cards). Wording follows the spec's copy rules: second person,
// standard terms, sentence-case labels, digits with units, no emoji.
use crate::icons::icon;
use crate::tokens::*;
use crate::widgets::*;
use egui::{CentralPanel, CornerRadius, Frame, Margin, Panel, RichText, ScrollArea, Sense, Stroke, Vec2};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// The sections in order, everyday first: (id, label, icon).
pub const SECTIONS: [(&str, &str, &str); 13] = [
    ("general", "General", "settings"), ("appearance", "Appearance", "palette"), ("personalization", "Personalization", "user"),
    ("chat", "Chat", "talk"), ("models", "Models", "cube"), ("performance", "Performance", "chart"), ("agent", "Agent", "agents"),
    ("tools", "Tools and permissions", "hand"), ("voice", "Voice", "mic"), ("connectors", "Connectors", "puzzle"),
    ("devices", "Mesh", "screen"), ("data", "Data and privacy", "lock"), ("advanced", "Advanced", "code"),
];

pub fn section_label(id: &str) -> &'static str { SECTIONS.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or("General") }

/// The one line under a section's title, for a section whose name alone doesn't say what it is.
pub fn section_description(id: &str) -> Option<&'static str> {
    match id {
        "devices" => Some("P2P Local Mesh: your phone and your other computers running Lightsmith, linked over Tailscale or your home network."),
        _ => None,
    }
}

/// Every setting, mapped from Bob's into the new sections with the new wording (settings-catalog.json).
pub fn catalog() -> Value { serde_json::from_str(include_str!("../settings-catalog.json")).expect("settings-catalog.json is valid") }

/// A few settings per section, in the catalog's shape, for pictures and tests until the full catalog is wired in.
pub fn sample_catalog() -> Value {
    json!({ "settings": [
        { "key": "userName", "section": "general", "label": "Your name", "description": "Used in greetings and in the assistant's replies.", "type": "text", "default": "" },
        { "key": "launchAtLogin", "section": "general", "label": "Launch at startup", "description": "Opens Lightsmith in the tray when you sign in.", "type": "switch", "default": false },
        { "key": "updates", "section": "general", "label": "Updates", "description": "How the app, Lamplight and the model catalog update.", "type": "select", "options": ["Automatic", "Notify only", "Off"], "default": "Automatic" },
        { "key": "theme", "section": "appearance", "label": "Theme", "description": "Light, dark or the system setting.", "type": "select", "options": ["System", "Light", "Dark"], "default": "System" },
        { "key": "animations", "section": "appearance", "label": "Animations", "description": "Motion in the interface. Off keeps everything still.", "type": "switch", "default": true },
        { "key": "plainStatus", "section": "personalization", "label": "Plain status messages", "description": "Shows standard labels instead of the assistant's own status lines.", "type": "switch", "default": false },
        { "key": "showReasoning", "section": "chat", "label": "Show reasoning", "description": "Shows the model's reasoning above each reply.", "type": "switch", "default": true },
        { "key": "defaultModel", "section": "models", "label": "Default model", "description": "Used for every task unless model routing picks another.", "type": "select", "options": ["Qwen3.6 35B-A3B", "Qwen3.8 27B"], "default": "Qwen3.6 35B-A3B" },
        { "key": "routing", "section": "models", "label": "Model routing", "description": "Single model skips model switching, about 20 s each.", "type": "select", "options": ["Single model", "Automatic by task"], "default": "Single model" },
        { "key": "contextSize", "section": "performance", "label": "Context size", "description": "Tokens the model keeps in view. Larger uses more VRAM.", "type": "select", "options": ["32K", "64K", "128K"], "default": "128K" },
        { "key": "kvCache", "section": "performance", "label": "KV cache precision", "description": "Lower precision fits more context in VRAM.", "type": "select", "options": ["F16", "Q8", "Q4"], "default": "Q8" },
        { "key": "turbo", "section": "performance", "label": "Fast mode", "description": "Enables speed optimizations that slightly reduce output quality.", "type": "switch", "default": false },
        { "key": "engineUpdates", "section": "performance", "label": "Lamplight engine", "description": "The inference engine that runs your models on this computer.", "type": "action", "action": "Check for updates" },
        { "key": "hotExperts", "section": "performance", "advanced": true, "label": "MoE expert cache", "description": "Keeps the most-used experts in VRAM when an MoE model does not fit.", "type": "switch", "default": true },
        { "key": "mtp", "section": "performance", "advanced": true, "label": "Multi-token prediction", "description": "Drafts several tokens per step on models that support it.", "type": "switch", "default": true },
        { "key": "effort", "section": "agent", "label": "Effort", "description": "How much work the assistant does before it answers.", "type": "select", "options": ["Low · Minimus", "Medium · Medius", "High · Magnus", "Max · Maximus"], "default": "Medium · Medius" },
        { "key": "webSearch", "section": "tools", "label": "Web search", "description": "Search the web and read pages when needed. Only queries and URLs leave this computer.", "type": "switch", "default": true },
        { "key": "voiceOn", "section": "voice", "label": "Read replies aloud", "description": "Speaks each reply with the selected voice.", "type": "switch", "default": false },
        { "key": "dataFolder", "section": "data", "label": "Data folder", "description": "Where chats, memory and settings are stored.", "type": "path", "default": "" },
        { "key": "traceLog", "section": "advanced", "label": "Trace log", "description": "Records every model call for diagnostics. Uses disk space.", "type": "switch", "default": false },
    ]})
}

/// The settings window. Values start at their defaults until the app loads real ones with [`Settings::load`]; every
/// edit is queued in `changes` (and every action button in `actions`) for the app to save.
pub struct Settings {
    /// The catalog's settings, plus one row per entry of its `merges` (type "merge", key "merge:<id>").
    pub catalog: Vec<Value>,
    pub values: Map<String, Value>,
    pub section: String,
    pub query: String,
    pub show_advanced: bool,
    /// Options for selects that the app supplies at run time: key -> (stored value, label).
    pub options: HashMap<String, Vec<(String, String)>>,
    /// Secrets the app says are saved (it never sends them back).
    pub saved: HashMap<String, bool>,
    /// One line under a row: "Saving", "Saved" or what went wrong.
    pub notes: HashMap<String, (Status, String)>,
    /// Edits not yet handed to the app: (key, new value).
    pub changes: Vec<(String, Value)>,
    /// Action rows pressed and not yet handled (their keys).
    pub actions: Vec<String>,
    /// Text being typed into a field; saved when the field loses focus or Enter is pressed.
    drafts: HashMap<String, String>,
}

/// Whether a value counts as "on" for showing the rows that belong to it.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    }
}

impl Settings {
    pub fn new(catalog: Value) -> Self {
        let mut rows: Vec<Value> = catalog.get("settings").and_then(|s| s.as_array()).cloned().unwrap_or_default();
        let values = rows.iter().filter_map(|s| Some((s.get("key")?.as_str()?.to_string(), s.get("default").cloned().unwrap_or(Value::Null)))).collect();
        // A merged row sits after the setting it names in "after" (at the end of its section otherwise).
        for (id, m) in catalog.get("merges").and_then(|m| m.as_object()).into_iter().flatten() {
            let mut row = m.clone();
            row["key"] = json!(format!("merge:{}", id));
            row["type"] = json!("merge");
            row["advanced"] = json!(false);
            let at = m.get("after").and_then(|a| a.as_str()).and_then(|a| rows.iter().position(|r| r["key"] == a)).map(|i| i + 1)
                .or_else(|| rows.iter().rposition(|r| r["section"] == m["section"]).map(|i| i + 1)).unwrap_or(rows.len());
            rows.insert(at, row);
        }
        Settings { catalog: rows, values, section: "general".into(), query: String::new(), show_advanced: false, options: HashMap::new(),
                   saved: HashMap::new(), notes: HashMap::new(), changes: Vec::new(), actions: Vec::new(), drafts: HashMap::new() }
    }

    /// A value read from the app: shown, not saved again.
    pub fn load(&mut self, key: &str, v: Value) { self.drafts.remove(key); self.values.insert(key.into(), v); }

    /// A change made here: shown at once and queued for saving.
    pub fn set(&mut self, key: &str, v: Value) {
        if self.values.get(key) == Some(&v) { return; }
        self.values.insert(key.into(), v.clone());
        self.changes.push((key.into(), v));
    }

    fn row_of(&self, key: &str) -> Option<&Value> { self.catalog.iter().find(|r| r["key"] == key) }

    /// Whether the settings a row belongs to (its `parent`, and theirs) are on.
    pub fn parents_on(&self, s: &Value) -> bool {
        let mut p = s.get("parent").and_then(|p| p.as_str()).map(str::to_string);
        let mut hops = 0;
        while let Some(k) = p {
            if !truthy(self.values.get(&k)) || hops > 8 { return false; }
            p = self.row_of(&k).and_then(|r| r.get("parent")).and_then(|p| p.as_str()).map(str::to_string);
            hops += 1;
        }
        true
    }

    /// The option of a merged row that matches the current values, if any (otherwise it shows "Custom").
    pub fn merge_pick(&self, m: &Value) -> Option<usize> {
        m.get("options")?.as_array()?.iter().position(|o| o.get("set").and_then(|s| s.as_object())
            .is_some_and(|set| set.iter().all(|(k, v)| self.values.get(k).map(|x| truthy(Some(x)) == truthy(Some(v)) && (x.is_boolean() || x == v)).unwrap_or(false))))
    }

    /// Picks option `i` of a merged row: every key it names is set.
    pub fn merge_choose(&mut self, m: &Value, i: usize) {
        let set: Vec<(String, Value)> = m["options"][i]["set"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (k, v) in set { self.set(&k, v); }
    }

    /// The settings to show: the section's (those whose parent is on), or with a search, every match in any section.
    pub fn visible(&self) -> Vec<&Value> {
        let q = self.query.trim().to_lowercase();
        self.catalog.iter().filter(|s| {
            let f = |k: &str| s.get(k).and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            if q.is_empty() { f("section") == self.section && self.parents_on(s) } else { q.split_whitespace().all(|w| f("label").contains(w) || f("description").contains(w) || f("was").contains(w)) }
        }).collect()
    }

    /// Puts a section's settings back to their defaults (secrets, actions and merged rows have none).
    pub fn reset_section(&mut self, section: &str) {
        let back: Vec<(String, Value)> = self.catalog.iter()
            .filter(|s| s.get("section").and_then(|v| v.as_str()) == Some(section) && !matches!(s["type"].as_str(), Some("secret" | "action" | "merge")))
            .filter_map(|s| Some((s.get("key")?.as_str()?.to_string(), s.get("default")?.clone()))).collect();
        for (k, d) in back { self.set(&k, d); }
    }

    pub fn show(&mut self, root: &mut egui::Ui) {
        let t = crate::theme_of(root.ctx());
        Panel::left("sections").resizable(false).exact_size(220.0).frame(Frame::new().fill(t.surface).inner_margin(Margin::same(SPACE[2] as i8)))
            .show_inside(root, |ui| {
                ui.add_space(SPACE[1]);
                ui.label(strong("Settings", SUBTITLE).color(t.text));
                ui.add_space(SPACE[2]);
                search(ui, &mut self.query, "Search settings");
                ui.add_space(SPACE[2]);
                for (i, (id, label, ic)) in SECTIONS.iter().enumerate() {
                    if i == SECTIONS.len() - 1 { ui.add_space(SPACE[2]); ui.separator(); ui.add_space(SPACE[1]); }
                    let on = self.query.is_empty() && self.section == *id;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                    if on || resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), t.surface2); }
                    let col = if on { t.text } else { t.muted };
                    if let Some(img) = icon(ui.ctx(), ic, ICON_SMALL, col) { img.paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(ICON_SMALL))); }
                    ui.painter().text(egui::pos2(rect.left() + 34.0, rect.center().y), egui::Align2::LEFT_CENTER, *label, egui::FontId::proportional(BODY), col);
                    if resp.clicked() { self.section = id.to_string(); self.query.clear(); }
                }
            });
        CentralPanel::default().frame(Frame::new().fill(t.background).inner_margin(Margin::symmetric(SPACE[5] as i8, SPACE[4] as i8))).show_inside(root, |ui| {
            let title = if self.query.trim().is_empty() { section_label(&self.section).to_string() } else { format!("Results for \"{}\"", self.query.trim()) };
            ui.horizontal(|ui| {
                ui.label(strong(&title, TITLE).color(t.text));
                if self.query.trim().is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, Kind::Ghost, None, "Reset to defaults").clicked() { let s = self.section.clone(); self.reset_section(&s); }
                    });
                }
            });
            if let Some(d) = section_description(&self.section).filter(|_| self.query.trim().is_empty()) {
                ui.label(RichText::new(d).color(t.muted));
            }
            ui.add_space(SPACE[3]);
            let rows: Vec<Value> = self.visible().into_iter().cloned().collect();
            ScrollArea::vertical().show(ui, |ui| {
                if rows.is_empty() { ui.label(RichText::new("No settings match. Try another word.").color(t.muted)); return; }
                let (main, adv): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|s| !s.get("advanced").and_then(|a| a.as_bool()).unwrap_or(false));
                if !main.is_empty() { card(ui, |ui| for (i, s) in main.iter().enumerate() { if i > 0 { divider(ui); } self.row(ui, s); }); }
                if !adv.is_empty() {
                    ui.add_space(SPACE[3]);
                    let open = self.show_advanced || !self.query.trim().is_empty();
                    if button(ui, Kind::Ghost, Some(if open { "chevronDown" } else { "chevronRight" }), &format!("Advanced ({})", adv.len())).clicked() { self.show_advanced = !self.show_advanced; }
                    if open { card(ui, |ui| for (i, s) in adv.iter().enumerate() { if i > 0 { divider(ui); } self.row(ui, s); }); }
                }
            });
        });
    }

    fn row(&mut self, ui: &mut egui::Ui, s: &Value) {
        let g = |k: &str| s.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let key = g("key");
        let v = self.values.get(&key).cloned().unwrap_or(Value::Null);
        let mut next: Option<Value> = None;
        let mut merge_to: Option<usize> = None;
        let note = self.notes.get(&key).cloned();
        let desc = match &note { Some((_, n)) if !n.is_empty() => format!("{} {}", g("description"), n), _ => g("description") };
        setting_row(ui, &g("label"), &desc, |ui| match g("type").as_str() {
            "switch" => { let mut b = v.as_bool().unwrap_or(false); if switch(ui, &mut b).changed() { next = Some(json!(b)); } }
            "merge" => {
                let labels: Vec<String> = s["options"].as_array().into_iter().flatten().map(|o| o["label"].as_str().unwrap_or("").to_string()).collect();
                let cur = self.merge_pick(s);
                let shown = cur.map(|i| labels[i].clone()).unwrap_or_else(|| "Custom".into());
                let mut pick = cur;
                egui::ComboBox::from_id_salt(&key).selected_text(shown).width(180.0).show_ui(ui, |ui| {
                    for (i, l) in labels.iter().enumerate() { ui.selectable_value(&mut pick, Some(i), l.as_str()); }
                });
                if pick != cur { merge_to = pick; }
            }
            "select" => {
                let cur = match &v { Value::String(x) => x.clone(), Value::Null => String::new(), x => x.to_string() };
                let opts: Vec<(String, String)> = self.options.get(&key).cloned().unwrap_or_else(|| option_pairs(s));
                let shown = opts.iter().find(|(v, _)| *v == cur).map(|(_, l)| l.clone()).unwrap_or_else(|| if cur.is_empty() { "Choose".into() } else { sentence(&cur) });
                let mut pick = cur.clone();
                egui::ComboBox::from_id_salt(&key).selected_text(shown).width(180.0).show_ui(ui, |ui| {
                    for (v, l) in &opts { ui.selectable_value(&mut pick, v.clone(), l.as_str()); }
                });
                if pick != cur {
                    // Keep the app's type: a number stays a number, true/false stays a boolean.
                    next = Some(match &v {
                        Value::Number(_) => pick.parse::<i64>().map(|n| json!(n)).or_else(|_| pick.parse::<f64>().map(|n| json!(n))).unwrap_or(json!(pick)),
                        Value::Bool(_) => pick.parse::<bool>().map(|b| json!(b)).unwrap_or(json!(pick)),
                        _ => json!(pick),
                    });
                }
            }
            "multiselect" => {
                // A set of on/off flags stored as {"id": true, ...}.
                let opts: Vec<(String, String)> = self.options.get(&key).cloned().unwrap_or_else(|| option_pairs(s));
                let mut flags = v.as_object().cloned().unwrap_or_default();
                let on = opts.iter().filter(|(id, _)| flags.get(id).and_then(|x| x.as_bool()).unwrap_or(false)).count();
                let mut changed = false;
                egui::ComboBox::from_id_salt(&key).selected_text(format!("{} of {} on", on, opts.len())).width(180.0).show_ui(ui, |ui| {
                    for (id, l) in &opts {
                        let mut b = flags.get(id).and_then(|x| x.as_bool()).unwrap_or(false);
                        if ui.checkbox(&mut b, l.as_str()).changed() { flags.insert(id.clone(), json!(b)); changed = true; }
                    }
                });
                if changed { next = Some(Value::Object(flags)); }
            }
            "action" => { if button(ui, Kind::Secondary, None, &s.get("action").and_then(|a| a.as_str()).unwrap_or("Open").to_string()).clicked() { self.actions.push(key.clone()); } }
            ty => {
                let current = match &v { Value::String(x) => x.clone(), Value::Null => String::new(), Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string).or_else(|| x.get("path").and_then(|p| p.as_str()).map(str::to_string))).collect::<Vec<_>>().join("; "), x => x.to_string() };
                let secret = ty == "secret";
                let text = self.drafts.entry(key.clone()).or_insert_with(|| if secret { String::new() } else { current.clone() });
                let hint = if secret { if self.saved.get(&key) == Some(&true) { "Saved. Type to replace." } else { "Not set" } } else if ty == "path" { "Not set" } else { "" };
                let r = ui.add(egui::TextEdit::singleline(text).password(secret).hint_text(hint).desired_width(180.0));
                if r.lost_focus() {
                    let typed = text.trim().to_string();
                    if secret { if !typed.is_empty() { next = Some(json!(typed)); text.clear(); } }
                    else if typed != current {
                        next = Some(if ty == "list" || s.get("multiple").and_then(|m| m.as_bool()).unwrap_or(false) || v.is_array() {
                            // A list (folders, sites): typed as "a; b", saved as ["a", "b"].
                            json!(typed.split(';').map(|x| x.trim()).filter(|x| !x.is_empty()).collect::<Vec<_>>())
                        } else { match ty { "number" => typed.parse::<i64>().map(|n| json!(n)).or_else(|_| typed.parse::<f64>().map(|n| json!(n))).unwrap_or(json!(typed)), _ => json!(typed) } });
                    }
                }
            }
        });
        if let Some(i) = merge_to { self.merge_choose(s, i); }
        if let Some(nv) = next { if g("type") == "secret" { self.changes.push((key, nv)); } else { self.set(&key, nv); } }
    }
}

/// A select's (stored value, label) pairs: the catalog's optionLabels, or the value in sentence case.
pub fn option_pairs(s: &Value) -> Vec<(String, String)> {
    let vals: Vec<String> = s.get("options").and_then(|o| o.as_array()).into_iter().flatten().map(|o| match o { Value::String(x) => x.clone(), x => x.to_string() }).collect();
    let labels: Vec<&str> = s.get("optionLabels").and_then(|o| o.as_array()).into_iter().flatten().filter_map(|o| o.as_str()).collect();
    vals.iter().enumerate().map(|(i, v)| (v.clone(), labels.get(i).map(|l| l.to_string()).unwrap_or_else(|| sentence(v)))).collect()
}

/// "auto" -> "Auto": labels are sentence case.
pub fn sentence(v: &str) -> String { let mut c = v.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }

fn card(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let t = crate::theme_of(ui.ctx());
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

/// What the hardware check found (filled in by the app; the setup only shows it).
#[derive(Clone, Debug, Default)]
pub struct Hardware { pub gpu: String, pub vram_gb: f32, pub ram_gb: f32 }

/// The first-run setup: 8 cards, one decision each, with a review before anything downloads.
pub struct Setup { pub card: usize, pub name: String, pub folder: String, pub hw: Hardware, pub model: String, pub model_gb: f32,
                   pub voice: bool, pub stt: bool, pub vision: bool, pub web: bool, pub finished: bool,
                   /// The models offered on card 5: (id, name, download GB). Empty until the app answers.
                   pub choices: Vec<(String, String, f32)>, pub model_id: String,
                   /// Download size of each capability, from the model catalog.
                   pub voice_gb: f32, pub stt_gb: f32, pub vision_gb: f32,
                   /// The engine and the document search model, when they are not here yet.
                   pub engine_gb: f32, pub search_gb: f32,
                   /// Models already on this computer that can be the default one, by id. They come first in
                   /// `choices` too, with what is left to download (usually nothing).
                   pub here: Vec<String>,
                   /// You picked the model yourself, so a finished drive search doesn't change it.
                   pub picked: bool,
                   /// The drives are being searched for models.
                   pub searching: bool,
                   /// "Skip setup" was pressed: nothing is downloaded.
                   pub skipped: bool,
                   /// Set while the app is still answering (hardware check, model list) or after it failed.
                   pub wait: Option<String> }

impl Default for Setup {
    fn default() -> Self {
        Setup { card: 1, name: String::new(), folder: String::new(), hw: Hardware::default(), model: String::new(), model_gb: 0.0,
                voice: false, stt: false, vision: false, web: false, finished: false, choices: Vec::new(), model_id: String::new(),
                voice_gb: 0.4, stt_gb: 0.5, vision_gb: 0.9, engine_gb: 0.0, search_gb: 0.0, here: Vec::new(), picked: false, searching: false, skipped: false, wait: None }
    }
}

pub const SETUP_CARDS: usize = 8;

impl Setup {
    /// Total download for what is picked, in GB: only what is not on this computer yet.
    pub fn total_gb(&self) -> f32 { self.model_gb + self.engine_gb + self.search_gb + if self.voice { self.voice_gb } else { 0.0 } + if self.stt { self.stt_gb } else { 0.0 } + if self.vision { self.vision_gb } else { 0.0 } }

    /// Picks one of the offered models.
    pub fn choose(&mut self, id: &str) {
        if let Some((i, n, gb)) = self.choices.iter().find(|c| c.0 == id).cloned() { self.model_id = i; self.model = n; self.model_gb = gb; }
    }

    fn is_here(&self, id: &str) -> bool { self.here.iter().any(|h| h == id) }

    /// "On this computer", or the size of the download.
    fn size_words(gb: f32) -> String { if gb < 0.005 { "On this computer".into() } else if gb < 0.1 { format!("{:.0} MB", gb * 1000.0) } else { format!("{:.1} GB", gb) } }

    /// Still looking for models and none is known to be here: the model card waits, so it never offers a download you
    /// don't need.
    fn looking(&self) -> bool { self.searching && self.here.is_empty() }

    pub fn tier(&self) -> &'static str {
        match self.hw.vram_gb { v if v >= 20.0 => "Large models", v if v >= 12.0 => "Medium models", v if v >= 6.0 => "Small models", _ => "Processor only" }
    }

    pub fn step(&mut self, s: Step) {
        // The hardware and model cards wait for the app's answer; the last card needs a model once there are any.
        let blocked = (self.card == 4 || self.card == 5) && self.wait.is_some() || self.card == 5 && self.looking();
        let no_model = self.card == SETUP_CARDS && !self.choices.is_empty() && self.model_id.is_empty();
        match s {
            Step::Back => self.card = self.card.saturating_sub(1).max(1),
            Step::Next | Step::Skip if blocked || no_model => {}
            Step::Next | Step::Skip => { if self.card == SETUP_CARDS { self.finished = true } else { self.card += 1 } }
            Step::Stay => {}
        }
    }

    pub fn show(&mut self, root: &mut egui::Ui) -> Step {
        let t = crate::theme_of(root.ctx());
        let mut go = Step::Stay;
        CentralPanel::default().frame(Frame::new().fill(t.background).inner_margin(Margin::same(SPACE[5] as i8))).show_inside(root, |ui| {
            // The card sits in the middle; what is in it reads from the left.
            let w = ui.available_width().min(560.0);
            ui.add_space(0.0);
            ui.horizontal(|ui| { ui.add_space(((ui.available_width() - w) / 2.0).max(0.0)); ui.vertical(|ui| {
                ui.set_width(w);
                let nothing = self.total_gb() < 0.005;
                let total = if nothing { "Finish".to_string() } else { format!("Download {}", Self::size_words(self.total_gb())) };
                let (title, lead, action, optional) = match self.card {
                    1 => ("Set up Lightsmith", "8 steps, about 3 minutes. You can change everything later in Settings.", "Get started", false),
                    2 => ("Your name (optional)", "Used in greetings. Leave it blank to skip.", "Continue", true),
                    3 => ("Choose a data folder", "Chats, memory and models are stored here.", "Continue", false),
                    4 => ("Check your hardware", "Your GPU and memory decide which models run well.", "Continue", false),
                    5 => ("Choose a default model", if self.is_here(&self.model_id) { "Already on this computer. You can add others later." } else { "Recommended for your hardware. You can add others later." }, "Continue", false),
                    6 => ("Add capabilities (optional)", "Each one uses its own model.", "Continue", true),
                    7 => ("Privacy", "Choose what may leave this computer.", "Continue", false),
                    _ => ("Review", if nothing { "Everything is on this computer. Nothing is downloaded." } else { "Only what is not on this computer is downloaded. You can use the app meanwhile." }, total.as_str(), false),
                };
                let total_owned = action.to_string();
                go = wizard_card(ui, &Card { step: self.card, of: SETUP_CARDS, title, lead, action: &total_owned, optional }, |ui| {
                    self.body(ui);
                });
                ui.add_space(SPACE[2]);
                if button(ui, Kind::Ghost, None, "Skip setup and download nothing").clicked() { self.skipped = true; self.finished = true; }
            }); });
        });
        self.step(go);
        go
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        let t = crate::theme_of(ui.ctx());
        let line = |ui: &mut egui::Ui, a: &str, b: String| { ui.horizontal(|ui| { ui.label(RichText::new(a).color(t.muted)); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(b)); }); };
        match self.card {
            1 => { ui.label(RichText::new("Lightsmith runs AI models on this computer: chat, coding, research and tools, with nothing sent out unless you allow it.").color(t.text)); }
            2 => { ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("Your name").desired_width(f32::INFINITY)); }
            3 => { ui.add(egui::TextEdit::singleline(&mut self.folder).hint_text("Choose a folder").desired_width(f32::INFINITY));
                   ui.label(RichText::new("Avoid folders synced to cloud storage: models are large and change often.").size(SMALL).color(t.muted)); }
            4 if self.wait.is_some() => { ui.label(RichText::new(self.wait.clone().unwrap_or_default()).color(t.muted)); }
            4 => { line(ui, "GPU", if self.hw.gpu.is_empty() { "Not detected".into() } else { self.hw.gpu.clone() });
                   line(ui, "VRAM", format!("{:.0} GB", self.hw.vram_gb)); line(ui, "RAM", format!("{:.0} GB", self.hw.ram_gb));
                   ui.add_space(SPACE[1]); ui.horizontal(|ui| { badge(ui, Status::Ok, self.tier()); }); }
            5 if self.wait.is_some() => { ui.label(RichText::new(self.wait.clone().unwrap_or_default()).color(t.muted)); }
            5 if self.looking() => { ui.horizontal(|ui| badge(ui, Status::Busy, "Searching your drives"));
                   ui.label(RichText::new("Looking for models you already have. This can take a few minutes on large drives.").color(t.muted)); }
            5 => { line(ui, "Model", if self.model.is_empty() { "Choose after the hardware check".into() } else { self.model.clone() });
                   line(ui, "Download", Self::size_words(self.model_gb));
                   if self.searching { ui.horizontal(|ui| badge(ui, Status::Busy, "Still searching your drives for more")); }
                   if self.choices.len() > 1 {
                       let mut pick = self.model_id.clone();
                       egui::ComboBox::from_id_salt("setup-model").selected_text("Choose another").width(240.0).show_ui(ui, |ui| {
                           for (id, n, gb) in &self.choices { ui.selectable_value(&mut pick, id.clone(), if *gb >= 0.005 && self.here.contains(id) { format!("{}  On this computer, {} missing", n, Self::size_words(*gb)) } else { format!("{}  {}", n, Self::size_words(*gb)) }); }
                       });
                       if pick != self.model_id { self.choose(&pick); self.picked = true; }
                   } }
            6 => { for (on, label, gb) in [(&mut self.voice, "Voice", self.voice_gb), (&mut self.stt, "Speech-to-text", self.stt_gb), (&mut self.vision, "Vision", self.vision_gb)] {
                       ui.horizontal(|ui| { switch(ui, on); ui.label(format!("{}  ", label)); ui.label(RichText::new(Self::size_words(gb)).color(t.muted)); });
                   } }
            7 => { ui.horizontal(|ui| { switch(ui, &mut self.web); ui.label("Web search"); });
                   ui.label(RichText::new("Only search queries and page addresses leave this computer. Nothing else is sent.").size(SMALL).color(t.muted)); }
            _ => { line(ui, "Model", self.model.clone()); line(ui, "Data folder", self.folder.clone());
                   let caps: Vec<&str> = [(self.voice, "Voice"), (self.stt, "Speech-to-text"), (self.vision, "Vision")].iter().filter(|c| c.0).map(|c| c.1).collect();
                   line(ui, "Capabilities", if caps.is_empty() { "None".into() } else { caps.join(", ") });
                   line(ui, "Web search", if self.web { "On".into() } else { "Off".into() });
                   for (what, gb) in [("Engine", self.engine_gb), ("Document search", self.search_gb)] { if gb > 0.0 { line(ui, what, Self::size_words(gb)); } }
                   line(ui, "Total download", if self.total_gb() < 0.005 { "None".into() } else { Self::size_words(self.total_gb()) }); }
        }
    }
}

/// Every component on one page, for review.
#[derive(Default)]
pub struct Gallery { on: bool, query: String }

impl Gallery {
    pub fn show(&mut self, root: &mut egui::Ui) {
        let t = crate::theme_of(root.ctx());
        CentralPanel::default().frame(Frame::new().fill(t.background).inner_margin(Margin::same(SPACE[4] as i8))).show_inside(root, |ui| {
            ui.label(strong("Components", TITLE));
            heading(ui, "Buttons");
            ui.horizontal(|ui| { button(ui, Kind::Primary, Some("download"), "Download 4.2 GB"); button(ui, Kind::Secondary, None, "Connect"); button(ui, Kind::Ghost, Some("chevronLeft"), "Back"); button(ui, Kind::Danger, None, "Delete 3 chats"); });
            heading(ui, "Status");
            ui.horizontal(|ui| { badge(ui, Status::Ok, "Connected"); badge(ui, Status::Warn, "Update available"); badge(ui, Status::Bad, "Failed"); badge(ui, Status::Off, "Off"); badge(ui, Status::Busy, "Downloading"); });
            heading(ui, "Search");
            search(ui, &mut self.query, "Search settings");
            heading(ui, "Rows");
            card(ui, |ui| {
                setting_row(ui, "Web search", "Search the web and read pages when needed. Only queries and URLs leave this computer.", |ui| switch(ui, &mut self.on));
                divider(ui);
                connector_row(ui, "agents", "Claude", "Claude account", Status::Ok, "Connected", "Manage");
                divider(ui);
                connector_row(ui, "talk", "Discord", "Not set up", Status::Off, "Off", "Set up");
            });
            heading(ui, "Icons");
            ui.horizontal_wrapped(|ui| { for (n, _) in crate::icons::all().iter() { if let Some(i) = icon(ui.ctx(), n, ICON, t.text) { ui.add(i); } } });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_across_sections_and_reset_restores_defaults() {
        let mut s = Settings::new(sample_catalog());
        s.section = "performance".into();
        assert!(s.visible().iter().all(|v| v["section"] == "performance"));
        s.query = "vram".into();
        let hits: Vec<_> = s.visible().iter().map(|v| v["key"].as_str().unwrap().to_string()).collect();
        assert!(hits.contains(&"contextSize".to_string()) && hits.contains(&"hotExperts".to_string()), "{:?}", hits);
        s.values.insert("turbo".into(), json!(true));
        s.reset_section("performance");
        assert_eq!(s.values["turbo"], json!(false));
    }

    #[test]
    fn every_section_has_a_known_icon_and_sample_settings_land_in_real_sections() {
        for (_, _, ic) in SECTIONS { assert!(crate::icons::body(ic).is_some(), "{}", ic); }
        for v in sample_catalog()["settings"].as_array().unwrap() { assert!(SECTIONS.iter().any(|s| s.0 == v["section"]), "{}", v["key"]); }
    }

    #[test]
    fn the_full_catalog_loads_into_the_window_and_every_section_has_settings() {
        let s = Settings::new(catalog());
        assert!(s.catalog.len() > 300, "{} settings", s.catalog.len());
        for (id, _, _) in SECTIONS {
            let mut w = Settings::new(catalog()); w.section = id.into();
            assert!(!w.visible().is_empty(), "section {} is empty", id);
        }
        for v in &s.catalog { assert!(SECTIONS.iter().any(|x| x.0 == v["section"]), "{} is in an unknown section", v["key"]); }
    }

    #[test]
    fn setup_walks_eight_cards_and_totals_the_download() {
        let mut s = Setup { model_gb: 18.4, ..Default::default() };
        for _ in 0..7 { s.step(Step::Next); }
        assert_eq!(s.card, 8);
        s.voice = true;
        assert!((s.total_gb() - 18.8).abs() < 0.01);
        s.step(Step::Back); assert_eq!(s.card, 7);
        s.step(Step::Next); s.step(Step::Next); assert!(s.finished);
        assert_eq!(Setup { hw: Hardware { vram_gb: 16.0, ..Default::default() }, ..Default::default() }.tier(), "Medium models");
    }

    #[test]
    fn setup_waits_for_the_drive_search_only_when_no_model_is_known() {
        let mut s = Setup { card: 5, searching: true, choices: vec![("a".into(), "A".into(), 23.3)], model_id: "a".into(), ..Default::default() };
        s.step(Step::Next);
        assert_eq!(s.card, 5, "no download is offered before the search ends");
        s.here = vec!["b".into()];
        s.step(Step::Next);
        assert_eq!(s.card, 6);
        assert_eq!(Setup::size_words(0.0), "On this computer");
    }

    #[test]
    fn no_emoji_and_no_first_person_in_screen_text() {
        let src = include_str!("screens.rs").replace('\r', "");
        let code = src.split("#[cfg(test)]").next().unwrap();
        assert!(!code.chars().any(|c| ('\u{1F000}'..='\u{1FAFF}').contains(&c) || ('\u{2600}'..='\u{27BF}').contains(&c)));
        for w in ["\"I ", " I'm", " my ", "replicant", "brain"] { assert!(!code.contains(w), "found {:?}", w); }
    }
}
