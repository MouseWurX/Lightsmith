//! Alt Codes (view "alt-codes"): find a character by name or code and copy it, and (Windows) type any character
//! anywhere by its code: tap Right Ctrl, type the code, press Enter.
//!
//! The character list is lookup data from the plugin's page file (`data.characters`: code, name, group;
//! `data.common`: the codes shown first), made from the Unicode database by tools/alt-codes-characters.py.
//! Typing by code is off by default; the switch is kept in the plugin's data folder (<home>/plugin-data/alt-codes),
//! so it survives updates, and the hook starts with Lightsmith when it is on.
//!
//! Replaces the tray app Bob made on Dec 4 2026 (the capture rules in `capture.rs` list what was learned from it).
pub mod capture;
#[cfg(windows)]
mod win;

use crate::spec::PageSpec;
use lightsmith_shell::{Ctx, Page};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, setting_row, strong, switch, Kind, Status};
use egui::{CornerRadius, FontId, Frame, Margin, RichText, Stroke, Ui};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// Most results drawn at once.
const MAX_RESULTS: usize = 120;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub ch: char,
    pub name: String,
    pub group: String,
}

/// The character list from page data. Bad rows are skipped.
pub fn entries(data: &Value) -> Vec<Entry> {
    data.get("characters").and_then(Value::as_array).map(|rows| rows.iter().filter_map(|r| {
        let r = r.as_array()?;
        let ch = capture::character(r.first()?.as_str()?)?;
        let name = r.get(1)?.as_str()?.trim().to_string();
        let group = r.get(2).and_then(Value::as_str).unwrap_or("").to_string();
        (!name.is_empty()).then_some(Entry { ch, name, group })
    }).collect()).unwrap_or_default()
}

/// "U+2014".
pub fn code_of(c: char) -> String { format!("U+{:04X}", c as u32) }

/// What a search finds: a code ("2014", "U+2014", "0x2014") finds that character even if it isn't listed; a pasted
/// character finds itself; otherwise every word must appear in the name.
pub fn search(list: &[Entry], query: &str) -> Vec<Entry> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let bare = q.trim_start_matches("U+").trim_start_matches("u+").trim_start_matches("0x");
    if bare.len() <= capture::MAX_DIGITS && bare.chars().all(|c| c.is_ascii_hexdigit()) {
        if let Some(ch) = capture::character(bare) {
            out.push(list.iter().find(|e| e.ch == ch).cloned().unwrap_or(Entry { ch, name: "Not in the list".into(), group: String::new() }));
        }
    }
    let mut cs = q.chars();
    if let (Some(one), None) = (cs.next(), cs.next()) {
        if !one.is_ascii_alphanumeric() {
            if let Some(e) = list.iter().find(|e| e.ch == one) { out.push(e.clone()); }
        }
    }
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(str::to_string).collect();
    for e in list {
        let n = e.name.to_lowercase();
        if words.iter().all(|w| n.contains(w.as_str())) && !out.iter().any(|o| o.ch == e.ch) {
            out.push(e.clone());
        }
    }
    out
}

pub struct AltCodesView {
    spec: PageSpec,
    list: Vec<Entry>,
    common: Vec<char>,
    query: String,
    /// Characters the app's font can draw, worked out once.
    drawable: Option<HashMap<char, bool>>,
    /// Type by code anywhere. Off by default.
    anywhere: bool,
    note: Option<(Status, String)>,
    copied: Option<char>,
    data_dir: Option<PathBuf>,
}

impl AltCodesView {
    pub fn new(spec: PageSpec) -> Self {
        let list = entries(&spec.data);
        let common = spec.data.get("common").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|c| c.as_str().and_then(capture::character)).collect()).unwrap_or_default();
        let data_dir = (!spec.dir.as_os_str().is_empty()).then(|| spec.dir.parent().and_then(|p| p.parent()).map(|h| h.join("plugin-data").join(&spec.plugin))).flatten();
        AltCodesView { spec, list, common, query: String::new(), drawable: None, anywhere: false, note: None, copied: None, data_dir }
    }

    fn settings_file(&self) -> Option<PathBuf> { self.data_dir.as_ref().map(|d| d.join("settings.json")) }

    fn save(&self) {
        let Some(f) = self.settings_file() else { return };
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(f, serde_json::json!({ "type_anywhere": self.anywhere }).to_string());
    }

    /// Turns typing by code on or off, and says how it went.
    fn apply(&mut self) {
        #[cfg(windows)]
        {
            if self.anywhere {
                match win::start() {
                    Ok(()) => self.note = None,
                    Err(e) => { self.anywhere = false; self.note = Some((Status::Bad, format!("Couldn't turn on: {e}."))); }
                }
            } else {
                win::stop();
                self.note = None;
            }
        }
        #[cfg(not(windows))]
        {
            self.anywhere = false;
        }
    }

    fn can_draw(&mut self, ui: &Ui, c: char) -> bool {
        let map = self.drawable.get_or_insert_with(HashMap::new);
        *map.entry(c).or_insert_with(|| ui.ctx().fonts_mut(|f| f.has_glyph(&FontId::proportional(BODY), c)))
    }

    fn row(&mut self, ui: &mut Ui, e: &Entry) {
        let t = widgets::theme(ui);
        let drawable = self.can_draw(ui, e.ch);
        ui.horizontal(|ui| {
            let glyph = if drawable { e.ch.to_string() } else { "\u{25A1}".to_string() };
            ui.add_sized([SPACE[5] * 1.5, SPACE[4]], egui::Label::new(RichText::new(glyph).size(TITLE).color(t.text)));
            ui.label(RichText::new(code_of(e.ch)).size(SMALL).color(t.muted).monospace());
            ui.label(RichText::new(&e.name).size(BODY).color(t.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let word = if self.copied == Some(e.ch) { "Copied" } else { "Copy" };
                if button(ui, Kind::Ghost, None, word).clicked() {
                    ui.ctx().copy_text(e.ch.to_string());
                    self.copied = Some(e.ch);
                }
            });
        });
    }
}

impl Page for AltCodesView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }

    fn start(&mut self, _cx: &mut Ctx) {
        let on = self.settings_file().and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("type_anywhere").and_then(Value::as_bool)).unwrap_or(false);
        if on {
            self.anywhere = true;
            self.apply();
        }
    }

    fn show(&mut self, ui: &mut Ui, _cx: &mut Ctx) {
        egui::ScrollArea::vertical().id_salt("alt-codes").auto_shrink([false, false]).show(ui, |ui| {
            let t = widgets::theme(ui);
            ui.add_space(SPACE[3]);
            ui.label(strong(self.spec.title, TITLE).color(t.text));
            ui.add_space(SPACE[0]);
            ui.label(RichText::new("Find a character by name or code and copy it, or type any character anywhere by its code.").size(BODY).color(t.muted));
            ui.add_space(SPACE[3]);

            card(ui, |ui| {
                let available = cfg!(windows);
                let changed = setting_row(ui, "Type by code anywhere",
                    "Tap Right Ctrl, type the code in hexadecimal (2014 for an em dash), then press Enter or Space. Esc takes the code back. Clicking, switching windows or pressing any other key leaves your text as it is. Works in most programs, but not in ones running as administrator.",
                    |ui| ui.add_enabled_ui(available, |ui| switch(ui, &mut self.anywhere).changed()).inner);
                if changed {
                    self.apply();
                    self.save();
                }
                pad(ui, |ui| {
                    if !available {
                        muted(ui, "Windows only for now. Search and copy below work on every system.");
                    }
                    if let Some((s, n)) = &self.note { badge(ui, *s, n); }
                    #[cfg(windows)]
                    if self.anywhere {
                        match win::LAST.lock().ok().and_then(|g| g.as_ref().map(|a| match a {
                            capture::Act::Type { text, .. } => (Status::Ok, format!("Last typed: {text}  {}", text.chars().next().map(code_of).unwrap_or_default())),
                            capture::Act::Rejected(code) => (Status::Warn, format!("{code} isn't a character, so nothing was typed.")),
                            capture::Act::Erase(_) => (Status::Off, String::new()),
                        })) {
                            Some((s, n)) if !n.is_empty() => { badge(ui, s, &n); }
                            _ => { badge(ui, Status::Ok, "On"); }
                        }
                    }
                });
            });
            ui.add_space(SPACE[2]);

            card(ui, |ui| {
                pad(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Search by name or code, such as \"arrow\" or 2014").desired_width(f32::INFINITY));
                    ui.add_space(SPACE[1]);
                    if self.query.trim().is_empty() {
                        ui.label(RichText::new("Common").size(SMALL).color(t.muted));
                        let common = self.common.clone();
                        ui.horizontal_wrapped(|ui| {
                            for c in common {
                                let name = self.list.iter().find(|e| e.ch == c).map(|e| e.name.clone()).unwrap_or_default();
                                let r = ui.add(egui::Button::new(RichText::new(c.to_string()).size(SUBTITLE))).on_hover_text(format!("{} {name}", code_of(c)));
                                if r.clicked() {
                                    ui.ctx().copy_text(c.to_string());
                                    self.copied = Some(c);
                                }
                            }
                        });
                        if let Some(c) = self.copied { muted(ui, &format!("Copied {c} ({}).", code_of(c))); }
                        muted(ui, &format!("{} characters to search. Any code can be typed, listed or not.", self.list.len()));
                    } else {
                        let found = search(&self.list, &self.query);
                        if found.is_empty() { muted(ui, "Nothing matches."); }
                        for e in found.iter().take(MAX_RESULTS) { self.row(ui, e); }
                        if found.len() > MAX_RESULTS { muted(ui, &format!("{} more; add a word to narrow the search.", found.len() - MAX_RESULTS)); }
                    }
                });
            });
            ui.add_space(SPACE[3]);
            let source = self.spec.data.get("source").and_then(Value::as_str).unwrap_or("Unicode character names");
            ui.label(RichText::new(format!("Names: {source}.")).size(CAPTION).color(t.muted));
            ui.add_space(SPACE[3]);
        });
    }
}

impl Drop for AltCodesView {
    fn drop(&mut self) {
        // Removing the plugin stops the hook.
        #[cfg(windows)]
        if self.anywhere { win::stop(); }
    }
}

fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let t = widgets::theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::same(SPACE[1] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

fn pad(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new().inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[1] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

fn muted(ui: &mut Ui, text: &str) {
    let t = widgets::theme(ui);
    ui.label(RichText::new(text).size(SMALL).color(t.muted));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Entry> {
        entries(&serde_json::json!({"characters": [["2014", "Em dash", "Punctuation"], ["2013", "En dash", "Punctuation"], ["2192", "Rightwards arrow", "Arrows"],
            ["D800", "bad", ""], ["zz", "bad", ""], ["00B0", ""], 5]}))
    }

    #[test]
    fn bad_rows_are_skipped() {
        let l = list();
        assert_eq!(l.len(), 3);
        assert_eq!(l[0], Entry { ch: '\u{2014}', name: "Em dash".into(), group: "Punctuation".into() });
    }

    #[test]
    fn search_finds_by_words_code_or_the_character_itself() {
        let l = list();
        let names = |q: &str| search(&l, q).into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names("dash"), ["Em dash", "En dash"]);
        assert_eq!(names("DASH em"), ["Em dash"]);
        assert_eq!(names("2014"), ["Em dash"]);
        assert_eq!(names("u+2192"), ["Rightwards arrow"]);
        assert_eq!(names("\u{2192}"), ["Rightwards arrow"]);
        assert_eq!(names("22D0"), ["Not in the list"], "any code works");
        assert!(names("D800").is_empty(), "not a character");
        assert!(names("   ").is_empty());
        assert_eq!(code_of('\u{B0}'), "U+00B0");
    }

    #[test]
    fn the_page_is_off_by_default_and_reads_nothing_at_construction() {
        let spec = PageSpec {
            plugin: "alt-codes".into(), plugin_name: "Alt Codes".into(), id: "alt-codes", title: "Alt Codes", icon: "pen",
            view: "alt-codes".into(), dir: PathBuf::new(), data: serde_json::json!({"common": ["2014", "nope"]}),
        };
        let v = AltCodesView::new(spec);
        assert!(!v.anywhere && v.data_dir.is_none());
        assert_eq!(v.common, vec!['\u{2014}']);
    }

    #[test]
    fn the_shipped_list_reads_whole() {
        let raw = include_str!("../../catalog/alt-codes/pages/alt-codes.json");
        let v: Value = serde_json::from_str(raw).unwrap();
        let data = &v["data"];
        let l = entries(data);
        assert_eq!(l.len(), data["characters"].as_array().unwrap().len(), "every shipped row is good");
        assert!(l.len() > 1000);
        assert!(search(&l, "em dash").iter().any(|e| e.ch == '\u{2014}'));
        assert!(raw.len() < 256 * 1024, "page files are capped at 256 KB");
    }
}
