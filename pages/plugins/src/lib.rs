//! Lightsmith's plugins: the catalog, install, update and remove, and the pages installed plugins add to the rail.
//!
//! Plugins stay out of sight until you install one: the rail shows only the core pages plus the pages of installed
//! plugins. The catalog is read only when you open this page (or press Check again), never at start, so Lightsmith
//! makes no network call for plugins unless you ask.
#[path = "../../../core/src/plugins.rs"]
pub mod rules;
pub mod spec;
pub mod store;
pub mod views;

use lightsmith_shell::{Ctx, Page, Reply, Slot};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, divider, heading, strong, Kind, Status};
use rules::{CatalogEntry, Found};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use store::{Fetch, Store};

const PAGE: &str = "plugins";

/// What the page is doing for one plugin.
#[derive(Clone, Debug, PartialEq)]
pub enum Busy { Installing, Removing }

pub struct PluginsPage {
    store: Option<Arc<Store>>,
    fetch: Arc<dyn Fetch>,
    catalog_url: String,
    /// None until the catalog has been read once.
    catalog: Option<Vec<CatalogEntry>>,
    catalog_problems: Vec<String>,
    catalog_error: Option<String>,
    checking: bool,
    installed: Vec<Found>,
    /// Pages this page has put in the rail: (page id, plugin id, plugin version).
    shown: Vec<(&'static str, String, String)>,
    /// Page files that couldn't be read, by plugin folder.
    page_problems: Vec<(String, String)>,
    busy: Vec<(String, Busy)>,
    confirm_remove: Option<String>,
    note: Option<(Status, String)>,
    /// The game plugins that keep a small model while you play (the brain's keepModelWhilePlaying); None until read.
    keep: Option<Vec<String>>,
    keep_asked: bool,
}

impl Default for PluginsPage {
    fn default() -> Self { Self::new() }
}

impl PluginsPage {
    /// The real page: home and catalog from this computer's environment, downloads over the internet.
    pub fn new() -> Self {
        let env = |k: &str| std::env::var(k).ok();
        Self::with(store::home(&env), store::catalog_url(&env), Arc::new(store::Net))
    }

    /// A page with its home folder, catalog address and fetcher given (tests pass fakes).
    pub fn with(home: Option<PathBuf>, catalog_url: String, fetch: Arc<dyn Fetch>) -> Self {
        PluginsPage {
            store: home.map(|h| Arc::new(Store::new(&h))),
            fetch,
            catalog_url,
            catalog: None,
            catalog_problems: Vec::new(),
            catalog_error: None,
            checking: false,
            installed: Vec::new(),
            shown: Vec::new(),
            page_problems: Vec::new(),
            busy: Vec::new(),
            confirm_remove: None,
            note: None,
            keep: None,
            keep_asked: false,
        }
    }

    pub fn installed(&self) -> &[Found] { &self.installed }
    pub fn catalog(&self) -> Option<&[CatalogEntry]> { self.catalog.as_deref() }
    pub fn note(&self) -> Option<&(Status, String)> { self.note.as_ref() }
    pub fn shown_pages(&self) -> Vec<&'static str> { self.shown.iter().map(|s| s.0).collect() }
    pub fn is_busy(&self, id: &str) -> bool { self.busy.iter().any(|(b, _)| b == id) }
    /// The game plugins that keep a small model while you play, as the brain last said.
    pub fn keeps(&self) -> Option<&[String]> { self.keep.as_deref() }

    /// The list with this game plugin's keep switch turned the other way.
    pub fn toggled_keep(&self, id: &str) -> Vec<String> {
        let mut k = self.keep.clone().unwrap_or_default();
        match k.iter().position(|x| x == id) {
            Some(i) => { k.remove(i); }
            None => k.push(id.to_string()),
        }
        k
    }

    fn save_keep(&mut self, id: &str, cx: &mut Ctx) {
        let list = self.toggled_keep(id);
        self.keep = Some(list.clone());
        cx.spawn(PAGE, "keep", move |b| b.post("/api/settings", &serde_json::json!({ "keepModelWhilePlaying": list })));
    }

    fn version_of(&self, id: &str) -> Option<&str> {
        self.installed.iter().find(|f| f.folder == id).and_then(|f| f.manifest.as_ref().ok()).map(|m| m.version.as_str())
    }

    /// Reads the plugins folder again and brings the rail in line with it: pages of new or updated plugins are
    /// added, pages of removed or updated ones are taken out.
    pub fn rescan(&mut self, cx: &mut Ctx) {
        self.installed = self.store.as_ref().map(|s| s.installed()).unwrap_or_default();
        let mut wanted: Vec<(spec::PageSpec, String)> = Vec::new();
        self.page_problems.clear();
        let mut ids = BTreeSet::new();
        for f in &self.installed {
            let Ok(m) = &f.manifest else { continue };
            if !m.platforms.is_empty() && !m.platforms.iter().any(|p| p == rules::this_platform()) {
                continue;
            }
            let dir = self.store.as_ref().map(|s| s.dir.join(&f.folder)).unwrap_or_default();
            for p in &m.pages {
                match spec::read(m, &dir, p) {
                    Ok(s) if !ids.insert(s.id) => self.page_problems.push((f.folder.clone(), format!("page id \"{}\" is already taken", s.id))),
                    Ok(s) => wanted.push((s, m.version.clone())),
                    Err(e) => self.page_problems.push((f.folder.clone(), e)),
                }
            }
        }
        // Out: pages no longer wanted, or whose plugin changed version (they come back fresh below).
        let keep = |s: &(&'static str, String, String)| wanted.iter().any(|(w, v)| w.id == s.0 && w.plugin == s.1 && *v == s.2);
        for s in self.shown.iter().filter(|s| !keep(s)) {
            cx.remove_pages.push(s.0.to_string());
        }
        self.shown.retain(keep);
        for (s, v) in wanted {
            if self.shown.iter().any(|x| x.0 == s.id) {
                continue;
            }
            self.shown.push((s.id, s.plugin.clone(), v));
            cx.add_pages.push(views::make(s));
        }
    }

    /// Reads the catalog in the background.
    pub fn check_catalog(&mut self, cx: &mut Ctx) {
        if self.checking {
            return;
        }
        self.checking = true;
        self.catalog_error = None;
        let (url, fetch) = (self.catalog_url.clone(), self.fetch.clone());
        cx.spawn(PAGE, "catalog", move |_| {
            let raw = fetch.get(&url, store::MAX_CATALOG_BYTES)?;
            Ok(Value::String(String::from_utf8_lossy(&raw).into_owned()))
        });
    }

    /// Installs or updates one catalog entry in the background.
    pub fn install(&mut self, id: &str, cx: &mut Ctx) {
        let Some(st) = self.store.clone() else {
            self.note = Some((Status::Bad, "Lightsmith's home folder isn't known, so plugins can't be installed. Set LIGHTSMITH_HOME.".into()));
            return;
        };
        let Some(e) = self.catalog.as_ref().and_then(|c| c.iter().find(|e| e.id == id)).cloned() else { return };
        if self.is_busy(id) {
            return;
        }
        self.busy.push((id.to_string(), Busy::Installing));
        self.note = None;
        let fetch = self.fetch.clone();
        cx.spawn(PAGE, format!("install:{id}"), move |_| st.install(&e, fetch.as_ref()).map(|m| json!({ "name": m.name, "version": m.version })));
    }

    /// Removes one plugin folder in the background.
    pub fn remove(&mut self, folder: &str, cx: &mut Ctx) {
        let Some(st) = self.store.clone() else { return };
        if self.is_busy(folder) {
            return;
        }
        self.confirm_remove = None;
        self.busy.push((folder.to_string(), Busy::Removing));
        self.note = None;
        // Its pages leave the rail first, so nothing draws from a folder that is going away.
        for s in self.shown.iter().filter(|s| s.1 == folder) {
            cx.remove_pages.push(s.0.to_string());
        }
        self.shown.retain(|s| s.1 != folder);
        let f = folder.to_string();
        cx.spawn(PAGE, format!("remove:{folder}"), move |_| st.remove(&f).map(|_| Value::Null));
    }

    fn name_of(&self, id: &str) -> String {
        self.installed.iter().find(|f| f.folder == id).and_then(|f| f.manifest.as_ref().ok()).map(|m| m.name.clone())
            .or_else(|| self.catalog.as_ref().and_then(|c| c.iter().find(|e| e.id == id)).map(|e| e.name.clone()))
            .unwrap_or_else(|| id.to_string())
    }

    fn row(ui: &mut egui::Ui, icon_name: &str, name: &str, lines: &[String], right: impl FnOnce(&mut egui::Ui)) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        egui::Frame::new().inner_margin(egui::Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = SPACE[2];
                if let Some(img) = lightsmith_ui::icons::icon(ui.ctx(), icon_name, ICON, t.text) { ui.add(img); }
                let right_w = 260.0_f32.min(ui.available_width() * 0.45);
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - right_w - SPACE[3]).max(120.0));
                    ui.label(egui::RichText::new(name).size(BODY).color(t.text));
                    for l in lines.iter().filter(|l| !l.is_empty()) {
                        ui.label(egui::RichText::new(l).size(SMALL).color(t.muted));
                    }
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
}

pub fn size_words(bytes: u64) -> String {
    match bytes {
        b if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
        b if b >= 1024 => format!("{} KB", b.div_ceil(1024)),
        b => format!("{b} bytes"),
    }
}

fn permission_words(p: &[String]) -> String {
    if p.is_empty() {
        return "Needs no access beyond its own pages".into();
    }
    let w: Vec<&str> = p.iter().map(|p| match p.as_str() {
        "brain" => "the assistant's brain",
        "files" => "its own folder",
        "network" => "the internet",
        other => other,
    }).collect();
    format!("Uses {}", w.join(", "))
}

fn platform_words(p: &[String]) -> String {
    let w: Vec<&str> = p.iter().map(|p| match p.as_str() { "windows" => "Windows", "macos" => "Mac", "linux" => "Linux", "android" => "Android", o => o }).collect();
    format!("{} only", w.join(", "))
}

impl Page for PluginsPage {
    fn id(&self) -> &'static str { PAGE }
    fn title(&self) -> &'static str { "Plugins" }
    fn words(&self) -> &'static str { "extensions add-ons catalog install" }
    fn icon(&self) -> &'static str { "puzzle" }
    fn slot(&self) -> Slot { Slot::Footer }

    fn start(&mut self, cx: &mut Ctx) {
        if let Some(s) = &self.store {
            s.tidy();
        }
        self.rescan(cx);
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        if r.tag == "keep" {
            match r.result {
                Ok(v) => self.keep = Some(v["keepModelWhilePlaying"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()),
                Err(e) => self.note = Some((Status::Bad, format!("The small-model setting wasn't read or saved: {e}"))),
            }
            return;
        }
        if r.tag == "catalog" {
            self.checking = false;
            match r.result.and_then(|v| rules::parse_catalog(v.as_str().unwrap_or(""))) {
                Ok((c, p)) => { self.catalog = Some(c); self.catalog_problems = p; }
                Err(e) => self.catalog_error = Some(e),
            }
            return;
        }
        let (what, id) = r.tag.split_once(':').unwrap_or((r.tag.as_str(), ""));
        let id = id.to_string();
        let name = self.name_of(&id);
        let was = self.version_of(&id).map(str::to_string);
        self.busy.retain(|(b, _)| *b != id);
        match (what, r.result) {
            ("install", Ok(v)) => {
                let ver = v["version"].as_str().unwrap_or("");
                let word = if was.is_some() { format!("{name} updated to {ver}.") } else { format!("{name} {ver} installed. Its pages are in the navigation rail.") };
                self.note = Some((Status::Ok, word));
            }
            ("install", Err(e)) => self.note = Some((Status::Bad, format!("{name} wasn't installed: {e}"))),
            ("remove", Ok(_)) => self.note = Some((Status::Ok, format!("{name} removed."))),
            ("remove", Err(e)) => self.note = Some((Status::Bad, format!("{name} wasn't removed: {e}"))),
            _ => {}
        }
        self.rescan(cx);
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        if self.catalog.is_none() && !self.checking && self.catalog_error.is_none() {
            self.check_catalog(cx); // first visit: you opened this page, so reading the catalog is expected
        }
        // A game plugin installed: ask the brain once which ones keep a small model while you play.
        if !self.keep_asked && self.installed.iter().any(|f| f.manifest.as_ref().is_ok_and(|m| !m.games.is_empty())) {
            self.keep_asked = true;
            cx.spawn(PAGE, "keep", |b| b.get("/api/settings"));
        }
        let mut act: Option<(&'static str, String)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong("Plugins", TITLE).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!self.checking, |ui| {
                        if button(ui, Kind::Secondary, None, if self.checking { "Checking..." } else { "Check again" }).clicked() { act = Some(("check", String::new())); }
                    });
                });
            });
            ui.label(egui::RichText::new("Add optional features from the catalog. Each one appears in the navigation rail only after you install it, and leaves when you remove it.").size(BODY).color(t.muted));
            if let Some((s, w)) = &self.note {
                ui.add_space(SPACE[2]);
                badge(ui, *s, w);
            }
            if self.store.is_none() {
                ui.add_space(SPACE[2]);
                badge(ui, Status::Bad, "Lightsmith's home folder isn't known. Set LIGHTSMITH_HOME to use plugins.");
            }

            heading(ui, "Installed");
            let installed: Vec<&Found> = self.installed.iter().collect();
            Self::card(ui, |ui| {
                if installed.is_empty() {
                    Self::row(ui, "puzzle", "No plugins installed", &["Install one from the catalog below.".into()], |_| {});
                }
                for (i, f) in installed.iter().enumerate() {
                    if i > 0 { divider(ui); }
                    let busy = self.busy.iter().find(|(b, _)| *b == f.folder).map(|(_, b)| b.clone());
                    match &f.manifest {
                        Ok(m) => {
                            let newer = self.catalog.as_ref().and_then(|c| c.iter().find(|e| e.id == m.id)).filter(|e| rules::newer(&e.version, &m.version));
                            let here = m.platforms.is_empty() || m.platforms.iter().any(|p| p == rules::this_platform());
                            let mut lines = vec![m.description.clone(), permission_words(&m.permissions)];
                            if !here { lines.push(format!("{}; its pages are hidden on this computer", platform_words(&m.platforms))); }
                            if !m.credits.is_empty() { lines.push(m.credits.clone()); }
                            for (_, e) in self.page_problems.iter().filter(|(p, _)| *p == f.folder) { lines.push(format!("Page problem: {e}")); }
                            Self::row(ui, "puzzle", &format!("{}  {}", m.name, m.version), &lines, |ui| {
                                match busy {
                                    Some(Busy::Installing) => { badge(ui, Status::Busy, "Updating"); }
                                    Some(Busy::Removing) => { badge(ui, Status::Busy, "Removing"); }
                                    None if self.confirm_remove.as_deref() == Some(f.folder.as_str()) => {
                                        if button(ui, Kind::Ghost, None, "Cancel").clicked() { act = Some(("cancel", String::new())); }
                                        if button(ui, Kind::Danger, None, "Remove").clicked() { act = Some(("remove", f.folder.clone())); }
                                        ui.label(egui::RichText::new("Remove it and its pages?").size(SMALL).color(t.text));
                                    }
                                    None => {
                                        if button(ui, Kind::Ghost, None, "Remove").clicked() { act = Some(("ask-remove", f.folder.clone())); }
                                        if let Some(e) = newer {
                                            if button(ui, Kind::Primary, Some("download"), &format!("Update to {}", e.version)).clicked() { act = Some(("install", e.id.clone())); }
                                        } else {
                                            badge(ui, Status::Ok, "Installed");
                                        }
                                    }
                                }
                            });
                            // A game plugin: Gaming mode can keep a small model running while you play it.
                            if !m.games.is_empty() {
                                if let Some(k) = &self.keep {
                                    let mut on = k.iter().any(|x| *x == m.id);
                                    ui.horizontal(|ui| {
                                        ui.add_space(SPACE[5]);
                                        if ui.checkbox(&mut on, "Keep a small model running while you play").changed() { act = Some(("keep", m.id.clone())); }
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            Self::row(ui, "warning", &f.folder, &[format!("Can't be used: {e}")], |ui| {
                                if busy.is_some() { badge(ui, Status::Busy, "Removing"); }
                                else if button(ui, Kind::Ghost, None, "Remove folder").clicked() { act = Some(("remove", f.folder.clone())); }
                            });
                        }
                    }
                }
            });

            heading(ui, "Catalog");
            Self::card(ui, |ui| {
                if let Some(e) = &self.catalog_error {
                    Self::row(ui, "warning", "The catalog couldn't be read", &[e.clone(), format!("Address: {}", self.catalog_url)], |_| {});
                    return;
                }
                let Some(cat) = &self.catalog else {
                    Self::row(ui, "hourglass", "Reading the catalog", &[], |ui| { badge(ui, Status::Busy, "Checking"); });
                    return;
                };
                let avail: Vec<&CatalogEntry> = cat.iter().filter(|e| !self.installed.iter().any(|f| f.folder == e.id)).collect();
                if avail.is_empty() {
                    Self::row(ui, "check", "Everything in the catalog is installed", &[], |_| {});
                }
                for (i, e) in avail.iter().enumerate() {
                    if i > 0 { divider(ui); }
                    let mut lines = vec![e.description.clone(), format!("{} · {} · version {}", permission_words(&e.permissions), size_words(e.size()), e.version)];
                    if !e.platforms.is_empty() { lines.push(platform_words(&e.platforms)); }
                    Self::row(ui, "puzzle", &e.name, &lines, |ui| {
                        if self.is_busy(&e.id) {
                            badge(ui, Status::Busy, "Installing");
                        } else if !e.works_here() {
                            badge(ui, Status::Off, "Not for this computer");
                        } else if button(ui, Kind::Primary, Some("download"), "Install").clicked() {
                            act = Some(("install", e.id.clone()));
                        }
                    });
                }
                for p in &self.catalog_problems {
                    divider(ui);
                    Self::row(ui, "warning", "A catalog entry was skipped", &[p.clone()], |_| {});
                }
            });
        });
        match act {
            Some(("check", _)) => { self.catalog = None; self.check_catalog(cx); }
            Some(("install", id)) => self.install(&id, cx),
            Some(("ask-remove", id)) => self.confirm_remove = Some(id),
            Some(("cancel", _)) => self.confirm_remove = None,
            Some(("remove", id)) => self.remove(&id, cx),
            Some(("keep", id)) => self.save_keep(&id, cx),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
