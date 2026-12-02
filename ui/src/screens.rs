// Lightsmith's first screens, built only from the components in widgets.rs: the settings window (one searchable list,
// 12 sections plus Advanced) and the first-run setup (8 cards). Wording follows the spec's copy rules: second person,
// standard terms, sentence-case labels, digits with units, no emoji.
use crate::icons::icon;
use crate::tokens::*;
use crate::widgets::*;
use egui::{CentralPanel, CornerRadius, Frame, Margin, Panel, RichText, ScrollArea, Sense, Stroke, Vec2};
use serde_json::{json, Map, Value};

/// The sections in order, everyday first: (id, label, icon).
pub const SECTIONS: [(&str, &str, &str); 13] = [
    ("general", "General", "settings"), ("appearance", "Appearance", "palette"), ("personalization", "Personalization", "user"),
    ("chat", "Chat", "talk"), ("models", "Models", "cube"), ("performance", "Performance", "chart"), ("agent", "Agent", "agents"),
    ("tools", "Tools and permissions", "hand"), ("voice", "Voice", "mic"), ("connectors", "Connectors", "puzzle"),
    ("devices", "Devices", "screen"), ("data", "Data and privacy", "lock"), ("advanced", "Advanced", "code"),
];

pub fn section_label(id: &str) -> &'static str { SECTIONS.iter().find(|s| s.0 == id).map(|s| s.1).unwrap_or("General") }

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

/// The settings window. Values start at their defaults; `values` is what the app saves.
pub struct Settings {
    pub catalog: Vec<Value>,
    pub values: Map<String, Value>,
    pub section: String,
    pub query: String,
    pub show_advanced: bool,
}

impl Settings {
    pub fn new(catalog: Value) -> Self {
        let catalog: Vec<Value> = catalog.get("settings").and_then(|s| s.as_array()).cloned().unwrap_or_default();
        let values = catalog.iter().filter_map(|s| Some((s.get("key")?.as_str()?.to_string(), s.get("default").cloned().unwrap_or(Value::Null)))).collect();
        Settings { catalog, values, section: "general".into(), query: String::new(), show_advanced: false }
    }

    /// The settings to show: the section's, or with a search, every match in any section.
    pub fn visible(&self) -> Vec<&Value> {
        let q = self.query.trim().to_lowercase();
        self.catalog.iter().filter(|s| {
            let f = |k: &str| s.get(k).and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            if q.is_empty() { f("section") == self.section } else { q.split_whitespace().all(|w| f("label").contains(w) || f("description").contains(w) || f("was").contains(w)) }
        }).collect()
    }

    pub fn reset_section(&mut self, section: &str) {
        for s in self.catalog.iter().filter(|s| s.get("section").and_then(|v| v.as_str()) == Some(section)) {
            if let (Some(k), Some(d)) = (s.get("key").and_then(|v| v.as_str()), s.get("default")) { self.values.insert(k.into(), d.clone()); }
        }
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
            ui.add_space(SPACE[3]);
            let rows: Vec<Value> = self.visible().into_iter().cloned().collect();
            ScrollArea::vertical().show(ui, |ui| {
                if rows.is_empty() { ui.label(RichText::new("No settings match. Try another word.").color(t.muted)); return; }
                let (main, adv): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|s| !s.get("advanced").and_then(|a| a.as_bool()).unwrap_or(false));
                card(ui, |ui| for (i, s) in main.iter().enumerate() { if i > 0 { divider(ui); } self.row(ui, s); });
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
        let mut v = self.values.get(&key).cloned().unwrap_or(Value::Null);
        let before = v.clone();
        setting_row(ui, &g("label"), &g("description"), |ui| match g("type").as_str() {
            "switch" => { let mut b = v.as_bool().unwrap_or(false); if switch(ui, &mut b).changed() { v = json!(b); } }
            "select" => {
                let mut cur = match &v { Value::String(x) => x.clone(), Value::Null => String::new(), x => x.to_string() };
                let opts: Vec<(String, String)> = option_pairs(s);
                let shown = opts.iter().find(|(v, _)| *v == cur).map(|(_, l)| l.clone()).unwrap_or_else(|| if cur.is_empty() { "Choose".into() } else { sentence(&cur) });
                egui::ComboBox::from_id_salt(&key).selected_text(shown).width(180.0).show_ui(ui, |ui| {
                    for (v, l) in &opts { ui.selectable_value(&mut cur, v.clone(), l.as_str()); }
                });
                let was = match &v { Value::String(x) => x.clone(), Value::Null => String::new(), x => x.to_string() };
                if cur != was { v = if matches!(before, Value::Number(_)) { cur.parse::<i64>().map(|n| json!(n)).or_else(|_| cur.parse::<f64>().map(|n| json!(n))).unwrap_or(json!(cur)) } else { json!(cur) }; }
            }
            "action" => { button(ui, Kind::Secondary, None, &s.get("action").and_then(|a| a.as_str()).unwrap_or("Open").to_string()); }
            ty => {
                let mut text = match &v { Value::String(x) => x.clone(), Value::Null => String::new(), x => x.to_string() };
                let hint = if ty == "path" { "Not set" } else { "" };
                if ui.add(egui::TextEdit::singleline(&mut text).password(ty == "secret").hint_text(hint).desired_width(180.0)).changed() {
                    v = if ty == "number" { text.parse::<f64>().map(|n| json!(n)).unwrap_or(json!(text)) } else { json!(text) };
                }
            }
        });
        if v != before { self.values.insert(key, v); }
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
                   pub voice: bool, pub stt: bool, pub vision: bool, pub web: bool, pub finished: bool }

impl Default for Setup {
    fn default() -> Self {
        Setup { card: 1, name: String::new(), folder: String::new(), hw: Hardware::default(), model: String::new(), model_gb: 0.0,
                voice: false, stt: false, vision: false, web: true, finished: false }
    }
}

pub const SETUP_CARDS: usize = 8;

impl Setup {
    /// Total download for what is picked, in GB (capabilities have fixed sizes).
    pub fn total_gb(&self) -> f32 { self.model_gb + if self.voice { 0.4 } else { 0.0 } + if self.stt { 0.5 } else { 0.0 } + if self.vision { 0.9 } else { 0.0 } }

    pub fn tier(&self) -> &'static str {
        match self.hw.vram_gb { v if v >= 20.0 => "Large models", v if v >= 12.0 => "Medium models", v if v >= 6.0 => "Small models", _ => "Processor only" }
    }

    pub fn step(&mut self, s: Step) {
        match s { Step::Back => self.card = self.card.saturating_sub(1).max(1), Step::Next | Step::Skip => { if self.card == SETUP_CARDS { self.finished = true } else { self.card += 1 } } Step::Stay => {} }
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
                let total = format!("Download {:.1} GB", self.total_gb());
                let (title, lead, action, optional) = match self.card {
                    1 => ("Set up Lightsmith", "8 steps, about 3 minutes. You can change everything later in Settings.", "Get started", false),
                    2 => ("Your name (optional)", "Used in greetings. Leave it blank to skip.", "Continue", true),
                    3 => ("Choose a data folder", "Chats, memory and models are stored here.", "Continue", false),
                    4 => ("Check your hardware", "Your GPU and memory decide which models run well.", "Continue", false),
                    5 => ("Choose a default model", "Recommended for your hardware. You can add others later.", "Continue", false),
                    6 => ("Add capabilities (optional)", "Each one is a separate download.", "Continue", true),
                    7 => ("Privacy", "Choose what may leave this computer.", "Continue", false),
                    _ => ("Review and download", "Downloads continue in Activity. You can use the app meanwhile.", total.as_str(), false),
                };
                let total_owned = action.to_string();
                go = wizard_card(ui, &Card { step: self.card, of: SETUP_CARDS, title, lead, action: &total_owned, optional }, |ui| {
                    self.body(ui);
                });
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
            4 => { line(ui, "GPU", if self.hw.gpu.is_empty() { "Not detected".into() } else { self.hw.gpu.clone() });
                   line(ui, "VRAM", format!("{:.0} GB", self.hw.vram_gb)); line(ui, "RAM", format!("{:.0} GB", self.hw.ram_gb));
                   ui.add_space(SPACE[1]); ui.horizontal(|ui| { badge(ui, Status::Ok, self.tier()); }); }
            5 => { line(ui, "Model", if self.model.is_empty() { "Choose after the hardware check".into() } else { self.model.clone() });
                   line(ui, "Download", format!("{:.1} GB", self.model_gb));
                   button(ui, Kind::Ghost, None, "Choose another"); }
            6 => { for (on, label, gb) in [(&mut self.voice, "Voice", 0.4), (&mut self.stt, "Speech-to-text", 0.5), (&mut self.vision, "Vision", 0.9)] {
                       ui.horizontal(|ui| { switch(ui, on); ui.label(format!("{}  ", label)); ui.label(RichText::new(format!("{:.1} GB", gb)).color(t.muted)); });
                   } }
            7 => { ui.horizontal(|ui| { switch(ui, &mut self.web); ui.label("Web search"); });
                   ui.label(RichText::new("Only search queries and page addresses leave this computer. Nothing else is sent.").size(SMALL).color(t.muted)); }
            _ => { line(ui, "Model", self.model.clone()); line(ui, "Data folder", self.folder.clone());
                   let caps: Vec<&str> = [(self.voice, "Voice"), (self.stt, "Speech-to-text"), (self.vision, "Vision")].iter().filter(|c| c.0).map(|c| c.1).collect();
                   line(ui, "Capabilities", if caps.is_empty() { "None".into() } else { caps.join(", ") });
                   line(ui, "Web search", if self.web { "On".into() } else { "Off".into() });
                   line(ui, "Total", format!("{:.1} GB", self.total_gb())); }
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
    fn no_emoji_and_no_first_person_in_screen_text() {
        let src = include_str!("screens.rs").replace('\r', "");
        let code = src.split("#[cfg(test)]").next().unwrap();
        assert!(!code.chars().any(|c| ('\u{1F000}'..='\u{1FAFF}').contains(&c) || ('\u{2600}'..='\u{27BF}').contains(&c)));
        for w in ["\"I ", " I'm", " my ", "replicant", "brain"] { assert!(!code.contains(w), "found {:?}", w); }
    }
}
