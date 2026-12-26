//! Lightsmith's Models page: the models on this computer, the catalog with how each model fits this computer,
//! downloads, adding a model file, and which model fills each role.
//!
//! It reads the brain's model API (GET /api/models, /api/roles, /api/hardware) when you open the page, and keeps the
//! download rows current from the brain's `downloads` events. Every button is one brain call (`state::*_call`).
//!
//! Model safety (decisions: uploader block and template check): catalog entries and found files from a blocked
//! Hugging Face uploader are left out here as well as in the brain, using the brain's own list
//! (`crates/brain/src/model_safety.rs`, included below, so there is one list). The chat template check runs where the model
//! is loaded (the engine launcher), so a file added here is still checked before it runs.
#[path = "../../../brain/src/model_safety.rs"]
#[allow(dead_code)]
pub mod safety;
pub mod refusal;
pub mod state;

use lightsmith_shell::{Ctx, Page, Reply};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, divider, heading, search, setting_row, strong, Kind, Status};
use serde_json::{json, Value};
use state::{Catalog, Cloud, Download, Fit, Hardware, Have, Role};

const PAGE: &str = "models";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab { Here, Catalog, Roles, Programs, Cloud }

/// A model file picked to add, after the brain looked inside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adding {
    pub file: String,
    pub name: String,
    pub facts: String,
    pub error: String,
    pub busy: bool,
}

pub struct ModelsPage {
    pub tab: Tab,
    pub hw: Option<Hardware>,
    /// The last GET /api/models answer, raw (the download call reads engines from it) and read.
    pub raw: Value,
    pub cat: Option<Catalog>,
    pub roles: Option<Vec<Role>>,
    /// The models behind each role set, once both the settings and the roles are read.
    pub sets: Option<Vec<Role>>,
    /// Cloud brains (GET /api/cloud-brains).
    pub cloud: Option<Cloud>,
    roles_raw: Value,
    settings_raw: Value,
    pub error: Option<String>,
    pub note: Option<(Status, String)>,
    pub query: String,
    pub category: String,
    pub adding: Option<Adding>,
    /// Answer without refusing, for the chat model (GET /api/refusal).
    pub refusal: refusal::Refusal,
    /// Ids with a call in flight (download, role, use, remove), so their buttons wait.
    pub busy: Vec<String>,
    loading: usize,
    loaded_once: bool,
}

impl Default for ModelsPage {
    fn default() -> Self { Self::new() }
}

impl ModelsPage {
    pub fn new() -> Self {
        ModelsPage { tab: Tab::Here, hw: None, raw: Value::Null, cat: None, roles: None, sets: None, cloud: None, roles_raw: Value::Null, settings_raw: Value::Null, error: None, note: None, query: String::new(), category: String::new(), adding: None, refusal: Default::default(), busy: Vec::new(), loading: 0, loaded_once: false }
    }

    /// A page filled from answers already in hand (pictures and tests): it reads nothing from the brain on open.
    pub fn with_answers(models: Value, roles: Value, settings: Value, hardware: Value) -> Self {
        let mut p = Self::new();
        p.loaded_once = true;
        for (tag, v) in [("models", models), ("roles", roles), ("settings", settings), ("hardware", hardware)] { p.on_get(tag, v); }
        p.on_get("cloud", json!({ "on": false, "brains": [] }));
        p
    }

    /// Reads the models, roles and hardware again.
    pub fn load(&mut self, cx: &mut Ctx) {
        self.loaded_once = true;
        for (tag, route) in [("models", "/api/models"), ("roles", "/api/roles"), ("settings", "/api/settings"), ("hardware", "/api/hardware"), ("cloud", "/api/cloud-brains")] {
            if tag == "hardware" && self.hw.is_some() { continue; }
            self.loading += 1;
            cx.spawn(PAGE, tag, move |b| b.get(route));
        }
        self.load_refusal(cx);
    }

    fn load_refusal(&mut self, cx: &mut Ctx) { cx.spawn(PAGE, "refusal", |b| b.get("/api/refusal")); }

    fn post(&mut self, cx: &mut Ctx, tag: String, (route, body): state::Call) {
        cx.spawn(PAGE, tag, move |b| b.post(route, &body));
    }

    /// The answer to a GET, read into the page.
    pub fn on_get(&mut self, tag: &str, v: Value) {
        match tag {
            "models" => { self.cat = Some(Catalog::read(&v)); self.raw = v; }
            "roles" => { self.roles = Some(state::read_roles(&v)); self.roles_raw = v; }
            "settings" => self.settings_raw = v,
            "hardware" => self.hw = Some(Hardware::read(&v)),
            "cloud" => self.cloud = Some(Cloud::read(&v)),
            "refusal" => self.refusal.read(v),
            _ => {}
        }
        if !self.roles_raw.is_null() && !self.settings_raw.is_null() { self.sets = Some(state::read_sets(&self.settings_raw, &self.roles_raw)); }
    }

    /// A `downloads` event: the rows change in place; a finished one reads the models again.
    pub fn on_downloads(&mut self, items: &Value) -> bool {
        let Some(c) = self.cat.as_mut() else { return false };
        let new: Vec<Download> = items.as_array().into_iter().flatten().map(Download::read).collect();
        let finished = new.iter().any(|d| d.state == "done" && c.downloads.iter().any(|o| o.id == d.id && o.state != "done"));
        c.downloads = new;
        finished
    }

    fn hw(&self) -> Hardware { self.hw.clone().unwrap_or_default() }

    fn pick_file(&mut self, cx: &mut Ctx) {
        let Some(p) = lightsmith_ui::dialog::file().set_title("Add a model file").add_filter("GGUF model", &["gguf"]).pick_file() else { return };
        let file = p.to_string_lossy().into_owned();
        if let Some(why) = state::file_refused(&file) {
            self.note = Some((Status::Bad, why));
            return;
        }
        self.inspect(&file, cx);
    }

    /// Asks the brain to look inside a model file before it is added.
    pub fn inspect(&mut self, file: &str, cx: &mut Ctx) {
        self.adding = Some(Adding { file: file.into(), busy: true, ..Default::default() });
        let f = file.to_string();
        cx.spawn(PAGE, "inspect", move |b| b.post("/api/own-models/inspect", &json!({ "file": f })));
    }

    pub fn on_inspected(&mut self, r: Result<Value, String>) {
        let Some(a) = self.adding.as_mut() else { return };
        a.busy = false;
        match r {
            Ok(v) if v.get("error").and_then(Value::as_str).is_some_and(|e| !e.is_empty()) => a.error = file_error(v["error"].as_str().unwrap_or("")),
            Ok(v) => {
                a.name = v["name"].as_str().unwrap_or("").to_string();
                let mut p: Vec<String> = Vec::new();
                if let Some(x) = v["arch"].as_str().filter(|x| !x.is_empty()) { p.push(format!("Architecture {x}")); }
                if let Some(x) = v["params"].as_f64() { p.push(format!("{} billion parameters", trim_num(x))); }
                if let Some(x) = v["sizeGB"].as_f64() { p.push(state::gb(x as f32)); }
                if let Some(x) = v["ctxTrain"].as_u64() { p.push(format!("{}K context", x / 1024)); }
                a.facts = p.join(" · ");
                // What else it needs before it runs (a lookup table in a file of its own).
                if let Some(n) = v["needs"].as_str() { a.facts.push_str(&format!("\n{n}")); }
                if let Some(f) = v["file"].as_str() { a.file = f.to_string(); }
            }
            Err(e) => a.error = e,
        }
    }

    fn row(ui: &mut egui::Ui, name: &str, tag: Option<(Status, &str)>, lines: &[String], right: impl FnOnce(&mut egui::Ui)) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        egui::Frame::new().inner_margin(egui::Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let right_w = 280.0_f32.min(ui.available_width() * 0.45);
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - right_w - SPACE[3]).max(160.0));
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(name).size(BODY).color(t.text));
                        if let Some((s, w)) = tag { badge(ui, s, w); }
                    });
                    for l in lines.iter().filter(|l| !l.is_empty()) { ui.label(egui::RichText::new(l).size(SMALL).color(t.muted)); }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
            });
        });
    }

    fn card(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        egui::Frame::new().fill(t.surface).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL))
            .show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); });
    }

    fn bar(ui: &mut egui::Ui, frac: f32) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(320.0), 4.0), egui::Sense::hover());
        ui.painter().rect_filled(r, egui::CornerRadius::same(2), t.border);
        let mut f = r;
        f.set_width(r.width() * frac);
        ui.painter().rect_filled(f, egui::CornerRadius::same(2), t.accent);
    }

    fn fit_badge(f: Fit) -> (Status, &'static str) {
        match f { Fit::Fits => (Status::Ok, "Fits"), Fit::Partly => (Status::Warn, "Partly in RAM"), Fit::TooLarge => (Status::Bad, "Too large"), Fit::Unknown => (Status::Off, "Fit unknown") }
    }

    /// The download controls for one open download (right side of a row).
    fn download_buttons(ui: &mut egui::Ui, d: &Download, act: &mut Option<(String, String)>) {
        let mut b = |ui: &mut egui::Ui, kind, label: &str, what: &str| if button(ui, kind, None, label).clicked() { *act = Some((what.into(), d.id.clone())); };
        b(ui, Kind::Ghost, "Cancel", "cancel");
        match d.state.as_str() {
            "downloading" | "queued" => b(ui, Kind::Secondary, "Pause", "pause"),
            "paused" => b(ui, Kind::Secondary, "Resume", "resume"),
            "failed" => b(ui, Kind::Primary, "Retry", "retry"),
            _ => {}
        }
    }

    fn download_rows(ui: &mut egui::Ui, list: &[&Download], act: &mut Option<(String, String)>) {
        Self::card(ui, |ui| {
            for (i, d) in list.iter().enumerate() {
                if i > 0 { divider(ui); }
                let word = match d.state.as_str() { "failed" => (Status::Bad, "Failed"), "paused" => (Status::Off, "Paused"), "queued" => (Status::Off, "Queued"), _ => (Status::Busy, "Downloading") };
                let name = if d.engine { format!("{} (engine)", d.name) } else { d.name.clone() };
                Self::row(ui, &name, Some(word), &[d.words()], |ui| Self::download_buttons(ui, d, act));
                if (d.state == "downloading" || d.state == "paused") && d.total > 0.0 {
                    ui.horizontal(|ui| { ui.add_space(SPACE[3]); Self::bar(ui, d.fraction()); });
                    ui.add_space(SPACE[1]);
                }
            }
        });
    }

    fn here_tab(&mut self, ui: &mut egui::Ui, act: &mut Option<(String, String)>) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let Some(c) = &self.cat else { return };
        let open = c.open_downloads();
        if !open.is_empty() {
            heading(ui, "Downloading");
            Self::download_rows(ui, &open, act);
        }
        heading(ui, "Models from other apps");
        let searching = self.busy.iter().any(|b| b == "drives");
        let scanning = self.busy.iter().any(|b| b == "scan");
        Self::card(ui, |ui| {
            let mut lines = vec!["Searches every drive for model files you already have and links them into the models folder. Nothing is copied, moved or deleted.".to_string()];
            if !c.drives.is_empty() { lines.push(c.drives.clone()); }
            Self::row(ui, "Find on my drives", None, &lines, |ui| {
                if searching { side_badge(ui, Status::Busy, "Searching"); return; }
                if button(ui, Kind::Secondary, None, "Find on my drives").clicked() { *act = Some(("drives".into(), String::new())); }
                if scanning { side_badge(ui, Status::Busy, "Scanning"); return; }
                if button(ui, Kind::Ghost, None, "Rescan folders").clicked() { *act = Some(("scan".into(), String::new())); }
            });
        });
        heading(ui, "Installed");
        let here = c.here();
        let default = c.active.iter().find(|(r, _)| r == "bob").map(|x| x.1.clone()).unwrap_or_default();
        Self::card(ui, |ui| {
            if here.is_empty() {
                Self::row(ui, "No models on this computer yet", None, &["Download one from the Catalog tab, or add a model file you already have.".into()], |_| {});
            }
            for (i, m) in here.iter().enumerate() {
                if i > 0 { divider(ui); }
                let roles = c.roles_of(&m.id);
                let mut lines = vec![m.facts()];
                if !roles.is_empty() { lines.push(format!("In use for: {}", roles.join(", "))); }
                if m.own { lines.push(format!("Local file: {}", m.own_file)); }
                let tag = match (m.have, m.own) {
                    (Have::Partial, _) => Some((Status::Warn, "Incomplete")),
                    (Have::Missing, true) => Some((Status::Bad, "File not found")),
                    _ if m.id == default => Some((Status::Ok, "Default")),
                    _ => None,
                };
                let busy = self.busy.contains(&m.id);
                let dl = c.download(&m.id);
                Self::row(ui, &m.name, tag, &lines, |ui| {
                    if busy { side_badge(ui, Status::Busy, "Working"); return; }
                    if let Some(d) = dl { Self::download_buttons(ui, d, act); return; }
                    if m.own && button(ui, Kind::Ghost, None, "Remove from list").clicked() { *act = Some(("remove-own".into(), m.id.clone())); }
                    if m.have == Have::Partial && m.can_download && button(ui, Kind::Primary, Some("download"), "Finish download").clicked() { *act = Some(("download".into(), m.id.clone())); }
                    if !m.path.is_empty() && button(ui, Kind::Ghost, Some("folder"), "Show in folder").clicked() { *act = Some(("reveal".into(), m.path.clone())); }
                    let chat = m.own || m.jobs.iter().any(|j| j == "bob");
                    if chat && m.have == Have::Installed && m.id != default && button(ui, Kind::Secondary, None, "Make default").clicked() { *act = Some(("use".into(), m.id.clone())); }
                });
            }
        });
        if self.refusal.view.is_object() {
            heading(ui, "Default model behavior");
            let r = &mut self.refusal;
            Self::card(ui, |ui| r.show(ui, act));
        }
        if !c.found.is_empty() {
            heading(ui, "Other model files found");
            ui.label(egui::RichText::new("Files in model folders on this computer that are in no list yet. Add a GGUF file to use it for chat.").size(SMALL).color(t.muted));
            ui.add_space(SPACE[1]);
            Self::card(ui, |ui| {
                for (i, x) in c.found.iter().enumerate() {
                    if i > 0 { divider(ui); }
                    let mut lines = vec![[state::category_label(&x.kind).to_string(), state::gb(x.size_gb), if x.folder_of.is_empty() { String::new() } else { format!("In the {} folder", x.folder_of) }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")];
                    lines.push(x.path.clone());
                    let gguf = x.path.to_lowercase().ends_with(".gguf") && x.kind == "chat";
                    Self::row(ui, &x.name, None, &lines, |ui| {
                        if gguf && button(ui, Kind::Secondary, None, "Add").clicked() { *act = Some(("inspect".into(), x.path.clone())); }
                    });
                }
            });
        }
    }

    fn catalog_tab(&mut self, ui: &mut egui::Ui, act: &mut Option<(String, String)>) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let hw = self.hw();
        let Some(c) = &self.cat else { return };
        ui.add_space(SPACE[2]);
        ui.horizontal(|ui| {
            let cats = c.categories();
            let shown = if self.category.is_empty() { "All categories".to_string() } else { state::category_label(&self.category).to_string() };
            egui::ComboBox::from_id_salt("models-category").selected_text(shown).width(200.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.category, String::new(), "All categories");
                for k in &cats { ui.selectable_value(&mut self.category, k.clone(), state::category_label(k)); }
            });
            ui.add_space(SPACE[1]);
            search(ui, &mut self.query, "Search models");
        });
        ui.label(egui::RichText::new("Already on another of your devices? Copy it from there: Settings, Mesh, Files between devices.").size(SMALL).color(t.muted));
        ui.add_space(SPACE[2]);
        let list = c.browse(&self.category, &self.query, &hw);
        let mut foot = format!("{} models", list.len());
        if !c.updated.is_empty() { foot.push_str(&format!(" · catalog of {}", c.updated)); }
        if self.hw.is_some() { foot.push_str(" · fit is estimated from each model's memory needs"); }
        ui.label(egui::RichText::new(foot).size(CAPTION).color(t.muted));
        ui.add_space(SPACE[1]);
        Self::card(ui, |ui| {
            if list.is_empty() {
                Self::row(ui, "No models match", None, &["Clear the search or pick another category.".into()], |_| {});
            }
            for (i, m) in list.iter().enumerate() {
                if i > 0 { divider(ui); }
                let f = state::fit(m.need_gb, &hw);
                let mut lines = vec![m.facts()];
                let mut fl = if f == Fit::Unknown { String::new() } else { format!("Needs about {} of memory", state::gb(m.need_gb)) };
                if m.recommended { fl = if fl.is_empty() { "Recommended".into() } else { format!("Recommended · {fl}") }; }
                lines.push(fl);
                if let Some(w) = &m.sign_in { lines.push(w.clone()); }
                if !m.not_yet.is_empty() { lines.push(format!("Not available yet. {}", m.not_yet)); }
                let tag = Some(Self::fit_badge(f));
                let busy = self.busy.contains(&m.id);
                let dl = c.download(&m.id);
                Self::row(ui, &m.name, tag, &lines, |ui| {
                    if busy { side_badge(ui, Status::Busy, "Starting"); return; }
                    if let Some(d) = dl { side_badge(ui, Status::Busy, if d.state == "downloading" { "Downloading" } else { "In downloads" }); return; }
                    let label = if m.have == Have::Partial { "Finish download".to_string() } else { format!("Download {}", state::gb(m.size_gb)) };
                    let can = m.can_download && m.sign_in.is_none() && m.not_yet.is_empty();
                    ui.add_enabled_ui(can, |ui| {
                        if button(ui, if f == Fit::TooLarge { Kind::Secondary } else { Kind::Primary }, Some("download"), label.trim()).clicked() { *act = Some(("download".into(), m.id.clone())); }
                    });
                });
            }
        });
    }

    fn roles_tab(&mut self, ui: &mut egui::Ui, act: &mut Option<(String, String)>) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let Some(roles) = &self.roles else { return };
        ui.add_space(SPACE[2]);
        ui.label(egui::RichText::new("Choose which model handles each kind of work. Only models on this computer are listed.").size(BODY).color(t.muted));
        heading(ui, "Language models");
        let (llm, other): (Vec<&Role>, Vec<&Role>) = roles.iter().partition(|r| matches!(r.id.as_str(), "bob" | "tinker" | "ledger" | "scout" | "reviewer" | "painter" | "housekeeping" | "eyes") || r.options.first().is_some_and(|o| o.1 == "Same as the default model"));
        let sets: Vec<&Role> = self.sets.iter().flatten().collect();
        for (n, group) in [llm, other, sets].into_iter().enumerate() {
            if group.is_empty() { continue; }
            if n == 1 { heading(ui, "Images, voice and search"); }
            if n == 2 {
                heading(ui, "Role sets");
                ui.label(egui::RichText::new("The models the Art, Coding, Office and Gaming role sets switch to. Choose the role set in use in Settings, Models.").size(SMALL).color(t.muted));
                ui.add_space(SPACE[1]);
            }
            Self::card(ui, |ui| {
                for (i, r) in group.iter().enumerate() {
                    if i > 0 { divider(ui); }
                    let key = if r.id.starts_with("set:") { r.id.clone() } else { format!("role:{}", r.id) };
                    let busy = self.busy.contains(&key);
                    setting_row(ui, &r.label, &r.what, |ui| {
                        if busy { side_badge(ui, Status::Busy, "Saving"); return; }
                        let shown = r.options.iter().find(|o| o.0 == r.current).map(|o| o.1.clone()).unwrap_or_else(|| if r.current.is_empty() { "None".into() } else { r.current.clone() });
                        let mut pick = r.current.clone();
                        ui.add_enabled_ui(r.options.iter().any(|o| o.0 != r.current), |ui| {
                            egui::ComboBox::from_id_salt(format!("role-{}", r.id)).selected_text(shown).width(220.0).show_ui(ui, |ui| {
                                for (v, l) in &r.options { ui.selectable_value(&mut pick, v.clone(), l); }
                            });
                        });
                        if pick != r.current { *act = Some((key.clone(), pick)); }
                    });
                }
            });
        }
    }

    /// The programs models run on: install, update, go back, remove.
    fn programs_tab(&mut self, ui: &mut egui::Ui, act: &mut Option<(String, String)>) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let Some(c) = &self.cat else { return };
        ui.add_space(SPACE[2]);
        ui.label(egui::RichText::new("The programs your models run on. A model's program is installed with it, so you only need this page to add, update or remove one yourself.").size(BODY).color(t.muted));
        ui.add_space(SPACE[2]);
        Self::card(ui, |ui| {
            for (i, p) in c.programs.iter().enumerate() {
                if i > 0 { divider(ui); }
                let tag = if !p.missing.is_empty() { Some((Status::Warn, "Update incomplete")) } else if p.installed { Some((Status::Ok, "Installed")) } else if p.unavailable.is_some() { Some((Status::Off, "Not available")) } else { None };
                let key = format!("program:{}", p.id);
                let busy = self.busy.contains(&key);
                let dl = c.program_download(&p.id);
                let mut lines = p.lines();
                if let Some(d) = dl { lines.push(d.words()); }
                Self::row(ui, &p.name, tag, &lines, |ui| {
                    if busy { side_badge(ui, Status::Busy, "Working"); return; }
                    if let Some(d) = dl { Self::download_buttons(ui, d, act); return; }
                    if p.unavailable.is_some() { return; }
                    let mut b = |ui: &mut egui::Ui, kind, label: &str, what: &str| if button(ui, kind, None, label).clicked() { *act = Some((format!("program-{what}"), p.id.clone())); };
                    if !p.missing.is_empty() { b(ui, Kind::Primary, "Finish update", "finish"); }
                    if !p.installed { b(ui, Kind::Primary, "Install", "install"); return; }
                    if p.can_swap && p.missing.is_empty() { b(ui, Kind::Secondary, "Get newest", "update"); }
                    if p.can_swap && !p.previous.is_empty() { b(ui, Kind::Ghost, "Go back", "back"); }
                    if p.own { b(ui, Kind::Ghost, "Remove", "uninstall"); }
                });
            }
        });
    }

    /// Cloud brains: off until the switch in Settings is on; each row says where the chat goes and whether the model
    /// can run privately instead.
    fn cloud_tab(&mut self, ui: &mut egui::Ui, act: &mut Option<(String, String)>) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let Some(c) = &self.cloud else { return };
        ui.add_space(SPACE[2]);
        ui.label(egui::RichText::new("Cloud brains answer from a company's servers. Everything the chat brain reads (your messages, files, pages and tool results) is sent there.").size(BODY).color(t.muted));
        if !c.on {
            ui.add_space(SPACE[2]);
            badge(ui, Status::Off, "Off. Turn on Cloud brains in Settings, Models to use one.");
        }
        ui.add_space(SPACE[2]);
        Self::card(ui, |ui| {
            for (i, b) in c.brains.iter().enumerate() {
                if i > 0 { divider(ui); }
                let tag = if b.in_use { Some((Status::Warn, "In use")) } else if b.open { Some((Status::Ok, "Open model")) } else { Some((Status::Off, "Cloud only")) };
                let busy = self.busy.contains(&b.id);
                Self::row(ui, &b.name, tag, &b.lines(), |ui| {
                    if busy { side_badge(ui, Status::Busy, "Saving"); return; }
                    if b.in_use { return; }
                    ui.add_enabled_ui(c.on && b.key_found, |ui| {
                        if button(ui, Kind::Secondary, None, "Use for chat").clicked() { *act = Some(("cloud-use".into(), b.id.clone())); }
                    });
                });
            }
        });
    }

    fn adding_card(&mut self, ui: &mut egui::Ui, act: &mut Option<(String, String)>) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let Some(a) = self.adding.as_mut() else { return };
        ui.add_space(SPACE[2]);
        egui::Frame::new().fill(t.surface).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(strong("Add a model file", SUBTITLE).color(t.text));
            ui.label(egui::RichText::new(&a.file).size(SMALL).color(t.muted));
            if a.busy { badge(ui, Status::Busy, "Reading the file"); return; }
            if !a.error.is_empty() {
                badge(ui, Status::Bad, &a.error);
                if button(ui, Kind::Ghost, None, "Close").clicked() { *act = Some(("add-cancel".into(), String::new())); }
                return;
            }
            if !a.facts.is_empty() { ui.label(egui::RichText::new(&a.facts).size(SMALL).color(t.muted)); }
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Name").size(BODY).color(t.text));
                ui.add(egui::TextEdit::singleline(&mut a.name).desired_width(280.0));
            });
            ui.label(egui::RichText::new("The file stays where it is. Its chat template is checked before the model first loads.").size(SMALL).color(t.muted));
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!a.name.trim().is_empty(), |ui| { if button(ui, Kind::Primary, None, "Add model").clicked() { *act = Some(("add".into(), String::new())); } });
                if button(ui, Kind::Ghost, None, "Cancel").clicked() { *act = Some(("add-cancel".into(), String::new())); }
            });
        });
    }

    fn run(&mut self, what: &str, arg: String, cx: &mut Ctx) {
        match what {
            "reload" => { self.note = None; self.load(cx); }
            "check" => { self.busy.push("check".into()); self.post(cx, "check".into(), ("/api/catalog/latest", json!({}))); }
            "tab-here" => self.tab = Tab::Here,
            "tab-catalog" => self.tab = Tab::Catalog,
            "tab-roles" => self.tab = Tab::Roles,
            "tab-programs" => self.tab = Tab::Programs,
            "drives" => { self.busy.push("drives".into()); self.post(cx, "drives".into(), ("/api/models/find-on-drives", json!({}))); }
            "scan" => { self.busy.push("scan".into()); self.post(cx, "scan".into(), ("/api/models/scan", json!({}))); }
            "tab-cloud" => self.tab = Tab::Cloud,
            "cloud-use" => { self.busy.push(arg.clone()); self.post(cx, format!("cloud-use:{arg}"), state::cloud_use_call(&arg)); }
            "pick" => self.pick_file(cx),
            "inspect" => { if let Some(why) = state::file_refused(&arg) { self.note = Some((Status::Bad, why)); } else { self.inspect(&arg, cx); } }
            "rf" => match refusal::call(&arg) {
                Some(c) => { self.refusal.busy = true; self.refusal.note = None; self.post(cx, format!("rf:{arg}"), c); }
                None => self.refusal.open = false,
            },
            "add-cancel" => self.adding = None,
            "add" => if let Some(a) = self.adding.as_mut() { a.busy = true; let c = state::add_call(&a.file, &a.name); self.post(cx, "add".into(), c); },
            "download" => { self.busy.push(arg.clone()); let c = state::download_call(&arg, &self.raw); self.post(cx, format!("download:{arg}"), c); }
            "use" => { self.busy.push(arg.clone()); self.post(cx, format!("use:{arg}"), state::use_call(&arg)); }
            "remove-own" => { self.busy.push(arg.clone()); self.post(cx, format!("remove-own:{arg}"), state::remove_own_call(&arg)); }
            "reveal" => { let p = std::path::Path::new(&arg); let _ = open::that_detached(p.parent().unwrap_or(p)); }
            w if w.starts_with("program-") => {
                let what = &w["program-".len()..];
                let Some(c) = state::program_call(what, &arg) else { return };
                self.busy.push(format!("program:{arg}"));
                self.post(cx, format!("{w}:{arg}"), c);
            }
            w if w.starts_with("set:") => {
                let key = w["set:".len()..].to_string();
                let Some(sets) = &self.sets else { return };
                let c = state::set_call(sets, &key, &arg);
                self.busy.push(w.to_string());
                self.post(cx, format!("set:{key}"), c);
            }
            w if w.starts_with("role:") => {
                let role = w["role:".len()..].to_string();
                self.busy.push(w.to_string());
                self.post(cx, format!("role:{role}"), state::role_call(&role, &arg));
            }
            w => if let Some(c) = state::download_action(w, &arg) { self.post(cx, format!("dl:{arg}"), c); },
        }
    }

    fn name_of(&self, id: &str) -> String {
        self.cat.as_ref().and_then(|c| c.model(id)).map(|m| m.name.clone()).unwrap_or_else(|| id.to_string())
    }
}

/// The brain's refusal of a file, in the page's words where we know it.
fn file_error(e: &str) -> String {
    let low = e.to_lowercase();
    if low.contains("isn't a .gguf") { "Only GGUF model files can be added.".into() }
    else if low.contains("can't find") { "The file was not found.".into() }
    else if low.contains("isn't a gguf") || low.contains("damaged") { "The file is not a readable GGUF model. It may be damaged or incomplete.".into() }
    else if low.contains("already on") { "This file is already in your list.".into() }
    else { e.to_string() }
}

/// A status badge on the right of a row, kept to its own height.
fn side_badge(ui: &mut egui::Ui, s: Status, w: &str) {
    // Sized to its words, so a right-to-left row doesn't stretch it.
    let text = ui.painter().layout_no_wrap(w.to_string(), egui::FontId::proportional(CAPTION), egui::Color32::WHITE).size().x;
    ui.allocate_ui_with_layout(egui::vec2(text + 8.0 + SPACE[0] + 2.0 + 16.0 + 2.0, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { badge(ui, s, w); });
}

fn trim_num(x: f64) -> String { if x.fract() == 0.0 { format!("{x:.0}") } else { format!("{x:.1}") } }

impl Page for ModelsPage {
    fn id(&self) -> &'static str { PAGE }
    fn title(&self) -> &'static str { "Models" }
    fn icon(&self) -> &'static str { "cube" }

    /// Back from Settings (or any page): read again, so a key just pasted or Cloud brains just turned on shows here at
    /// once, not after a restart (Bob's Dec 6 fix: a saved key counts at once).
    fn on_front(&mut self, cx: &mut Ctx) { if self.loaded_once && self.loading == 0 { self.load(cx); } }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        match ev["type"].as_str() {
            Some("settings-changed") if self.loaded_once && self.loading == 0 => self.load(cx),
            Some("downloads") => { if self.on_downloads(&ev["items"]) && self.loading == 0 { self.load(cx); } }
            // The refusal set-up moved on or ended (a Lab job; its end carries only its name).
            Some("lab") if self.loaded_once && ev["run"]["kind"] == "refusal-calibrate" => self.load_refusal(cx),
            Some("lab-done") if self.loaded_once && self.refusal.view["running"].is_object() => self.load_refusal(cx),
            Some("quick-connected") if self.loaded_once && self.loading == 0 => self.load(cx),
            _ => {}
        }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        let (what, id) = r.tag.split_once(':').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((r.tag.clone(), String::new()));
        match what.as_str() {
            "models" | "roles" | "settings" | "hardware" | "cloud" => {
                self.loading = self.loading.saturating_sub(1);
                match r.result {
                    Ok(v) => { self.error = None; self.on_get(&what, v); }
                    Err(e) => self.error = Some(e),
                }
                return;
            }
            "refusal" => { if let Ok(v) = r.result { self.on_get("refusal", v); } return; }
            "rf" => { self.refusal.reply(&id, r.result); return; }
            "inspect" => { self.on_inspected(r.result); return; }
            _ => {}
        }
        let key = if what.starts_with("program-") { format!("program:{id}") } else if what == "drives" || what == "scan" { what.clone() } else if what == "role" || what == "set" { format!("role:{id}") } else if what == "check" { "check".into() } else { id.clone() };
        self.busy.retain(|b| *b != key);
        if let Some(did) = what.strip_prefix("program-") {
            let name = self.cat.as_ref().and_then(|c| c.programs.iter().find(|p| p.id == id)).map(|p| p.name.clone()).unwrap_or_else(|| id.clone());
            self.note = Some(match (did, r.result) {
                ("back", Ok(_)) => (Status::Ok, format!("{name} is back on its previous version.")),
                ("uninstall", Ok(_)) => (Status::Ok, format!("{name} removed.")),
                (_, Ok(_)) => (Status::Ok, format!("{name} is downloading.")),
                ("back" | "uninstall", Err(e)) => (Status::Bad, format!("{name} was not changed: {e}")),
                (_, Err(e)) => (Status::Bad, format!("{name} could not be downloaded: {e}")),
            });
            self.load(cx);
            return;
        }
        let name = self.name_of(&id);
        let role_name = if what == "set" { state::SETS.iter().find(|x| x.0 == id).map(|x| x.1.to_string()).unwrap_or_else(|| id.clone()) } else { state::role_words(&id).map(|w| w.0.to_string()).unwrap_or_else(|| id.clone()) };
        self.note = Some(match (what.as_str(), r.result) {
            ("download", Ok(_)) => (Status::Ok, format!("{name} is downloading. Progress is under On this computer.")),
            ("download", Err(e)) => (Status::Bad, format!("{name} could not be downloaded: {e}")),
            ("use", Ok(_)) => (Status::Ok, format!("{name} is now the default model.")),
            ("use", Err(e)) => (Status::Bad, format!("{name} could not be made the default: {e}")),
            ("cloud-use", Ok(v)) => (Status::Warn, format!("Now chatting with a cloud brain. {}", v["where"].as_str().unwrap_or(""))),
            ("cloud-use", Err(e)) => (Status::Bad, format!("The cloud brain was not picked: {e}")),
            ("role", Ok(v)) if v.get("needsEngine").is_some_and(|e| e.is_string()) => (Status::Warn, format!("{role_name} saved. This model needs the Lamplight engine, which you can choose in Settings, Performance.")),
            ("role", Ok(_)) => (Status::Ok, format!("{role_name} saved.")),
            ("set", Ok(_)) => (Status::Ok, format!("{role_name} saved.")),
            ("set", Err(e)) => (Status::Bad, format!("{role_name} was not changed: {e}")),
            ("role", Err(e)) => (Status::Bad, format!("{role_name} was not changed: {e}")),
            ("remove-own", Ok(_)) => (Status::Ok, format!("{name} removed from the list. The file was not deleted.")),
            ("remove-own", Err(e)) => (Status::Bad, format!("{name} was not removed: {e}")),
            ("add", Ok(v)) => { let n = v["added"]["name"].as_str().unwrap_or("The model").to_string(); self.adding = None; (Status::Ok, format!("{n} added. Choose it under Roles to use it.")) }
            ("add", Err(e)) => { if let Some(a) = self.adding.as_mut() { a.busy = false; a.error = file_error(&e); } return; }
            ("check", Ok(v)) => {
                let res = &v["result"];
                if res["ok"] == json!(true) {
                    let n = res["added"].as_u64().unwrap_or(0);
                    (Status::Ok, if n == 0 { "The catalog is up to date.".into() } else { format!("Catalog updated: {n} new models.") })
                } else { (Status::Warn, "The catalog could not be checked. Check your connection and try again.".into()) }
            }
            ("check", Err(e)) => (Status::Bad, format!("The catalog could not be checked: {e}")),
            ("drives", Ok(v)) => (Status::Ok, v["text"].as_str().unwrap_or("The search is finished.").to_string()),
            ("drives", Err(e)) => (Status::Bad, format!("The drives could not be searched: {e}")),
            ("scan", Ok(_)) => (Status::Ok, "Folders scanned.".into()),
            ("scan", Err(e)) => (Status::Bad, format!("The folders could not be scanned: {e}")),
            ("dl", Err(e)) => (Status::Bad, format!("{name}: {e}")),
            ("dl", Ok(_)) => { self.load(cx); return; }
            _ => return,
        });
        if matches!(what.as_str(), "download" | "use" | "cloud-use" | "role" | "set" | "remove-own" | "add" | "check" | "drives" | "scan") { self.load(cx); }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        if !self.loaded_once { self.load(cx); } // opened for the first time: reading the models is expected
        let mut act: Option<(String, String)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong("Models", TITLE).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let checking = self.busy.iter().any(|b| b == "check");
                    ui.add_enabled_ui(!checking, |ui| { if button(ui, Kind::Ghost, None, if checking { "Checking..." } else { "Check for new models" }).clicked() { act = Some(("check".into(), String::new())); } });
                    if button(ui, Kind::Secondary, Some("file"), "Add a model file").clicked() { act = Some(("pick".into(), String::new())); }
                });
            });
            let spec = self.hw.as_ref().map(|h| if h.spec.is_empty() { String::new() } else { format!("This computer: {}", h.spec) }).unwrap_or_default();
            ui.label(egui::RichText::new(if spec.is_empty() { "Download models, see what fits this computer, and choose which model does what.".to_string() } else { spec }).size(BODY).color(t.muted));
            if let Some((s, w)) = &self.note { ui.add_space(SPACE[2]); badge(ui, *s, w); }
            if let Some(e) = &self.error {
                ui.add_space(SPACE[2]);
                ui.horizontal(|ui| { badge(ui, Status::Bad, &format!("Models could not be read: {e}")); if button(ui, Kind::Ghost, None, "Try again").clicked() { act = Some(("reload".into(), String::new())); } });
            }
            self.adding_card(ui, &mut act);
            ui.add_space(SPACE[3]);
            let here_n = self.cat.as_ref().map(|c| c.here().len()).unwrap_or(0);
            let dl_n = self.cat.as_ref().map(|c| c.open_downloads().len()).unwrap_or(0);
            ui.horizontal(|ui| {
                let tabs = [(Tab::Here, if dl_n > 0 { format!("On this computer ({here_n}) · {dl_n} downloading") } else { format!("On this computer ({here_n})") }, "tab-here"), (Tab::Catalog, "Catalog".into(), "tab-catalog"), (Tab::Roles, "Roles".into(), "tab-roles"), (Tab::Programs, "Programs".into(), "tab-programs"), (Tab::Cloud, "Cloud".into(), "tab-cloud")];
                for (tab, label, key) in tabs {
                    if button(ui, if self.tab == tab { Kind::Secondary } else { Kind::Ghost }, None, &label).clicked() { act = Some((key.into(), String::new())); }
                }
            });
            if self.cat.is_none() && self.error.is_none() {
                ui.add_space(SPACE[3]);
                badge(ui, Status::Busy, "Reading models");
                return;
            }
            match self.tab {
                Tab::Here => self.here_tab(ui, &mut act),
                Tab::Catalog => self.catalog_tab(ui, &mut act),
                Tab::Roles => self.roles_tab(ui, &mut act),
                Tab::Programs => self.programs_tab(ui, &mut act),
                Tab::Cloud => self.cloud_tab(ui, &mut act),
            }
            ui.add_space(SPACE[4]);
        });
        if let Some((w, a)) = act { self.run(&w, a, cx); }
    }
}

#[cfg(test)]
mod tests;
