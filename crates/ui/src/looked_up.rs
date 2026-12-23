//! Settings, Tools, Looked-up pages: the web pages the assistant read and kept in Lightwell (brain looked_up.rs), each
//! with what it took from the page, how sure it is, when it was read, and Delete.

use crate::panels::{dialog, get, muted, post, refused, say, st, Request};
use crate::tokens::{SMALL, SPACE};
use crate::widgets::{badge, button, divider, theme, Kind, Status};
use egui::{self, RichText, TextEdit, Ui};
use serde_json::{json, Value};

/// Entries drawn at once; the find box reaches the rest.
const SHOWN: usize = 100;

#[derive(Default)]
pub struct LookedUp {
    /// GET /api/knowledge/looked-up: { entries: [{ id, url, title, parts: [{ digest, read, status, checkAgain, due,
    /// others: [{ url, agrees }] }] }], on, held }.
    pub view: Value,
    pub find: String,
    /// Delete takes a second press: the entry waiting for it.
    pub confirm: Option<String>,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
}

/// The dot and words for a status.
fn sure(status: &str) -> (Status, &'static str) {
    match status {
        "confirmed" => (Status::Ok, "Confirmed"),
        "disputed" => (Status::Warn, "Disputed"),
        _ => (Status::Off, "Unverified"),
    }
}

/// "Read 2026-12-23. Check again from 2026-12-30."
fn dates(p: &Value) -> String {
    let next = match (st(p, "checkAgain"), p["due"] == json!(true)) {
        (d, _) if d.is_empty() => "Settled, so it is not checked again.".to_string(),
        (d, true) => format!("Due to be checked again since {d}."),
        (d, false) => format!("Checked again from {d}."),
    };
    format!("Read {}. {next}", st(p, "read"))
}

impl LookedUp {
    pub fn open() -> Self {
        LookedUp { out: vec![get("looked", "/api/knowledge/looked-up")], ..Default::default() }
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        if let Some(e) = refused(&r) {
            self.note = (Status::Bad, if what == "looked" { format!("Could not read the entries: {e}") } else { format!("That did not work: {e}") });
            return;
        }
        if what == "looked" {
            self.view = r.map(|x| x.1).unwrap_or(Value::Null);
        } else {
            self.note = (Status::Ok, "Deleted.".into());
            self.out.push(get("looked", "/api/knowledge/looked-up"));
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        if dialog(ctx, "looked-up", "Looked-up pages", |ui| self.body(ui)) { self.closed = true; }
    }

    /// The entries the find box leaves.
    fn found(&self) -> Vec<Value> {
        let q = self.find.trim().to_lowercase();
        let all = self.view["entries"].as_array().cloned().unwrap_or_default();
        all.into_iter().filter(|e| q.is_empty() || [st(e, "title"), st(e, "url")].into_iter().chain(e["parts"].as_array().into_iter().flatten().map(|p| st(p, "digest"))).any(|t| t.to_lowercase().contains(&q))).collect()
    }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        muted(ui, "Web pages the assistant read to answer you, kept on this computer so it can find them again without the web. Your questions are not kept. Your knowledge packs always come before these.");
        if self.view["on"] == json!(false) { say(ui, Status::Warn, "Remember what it looks up is off, so nothing new is added."); }
        if let Some(why) = self.view["held"].as_str() { say(ui, Status::Warn, why); }
        say(ui, self.note.0, &self.note.1);
        ui.add_space(SPACE[2]);
        let all = self.view["entries"].as_array().map_or(0, Vec::len);
        if all == 0 {
            if self.view.is_object() { muted(ui, "None yet. Ask something that needs the web, and the page it is answered from appears here."); }
            return;
        }
        ui.add(TextEdit::singleline(&mut self.find).hint_text("Find a page").desired_width(280.0));
        let found = self.found();
        muted(ui, &match (found.len(), all) {
            (1, 1) => "1 page.".into(),
            (n, _) if n == all => format!("{n} pages."),
            (n, _) => format!("{n} of {all} pages."),
        });
        let mut delete = None;
        for e in found.iter().take(SHOWN) {
            divider(ui);
            let id = st(e, "id");
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 130.0);
                    ui.label(RichText::new(st(e, "title")).color(t.text));
                    ui.hyperlink_to(RichText::new(st(e, "url")).size(SMALL), st(e, "url"));
                    for p in e["parts"].as_array().into_iter().flatten() {
                        ui.add_space(SPACE[1]);
                        ui.label(st(p, "digest"));
                        ui.horizontal_wrapped(|ui| {
                            let (dot, word) = sure(&st(p, "status"));
                            badge(ui, dot, word);
                            ui.label(RichText::new(dates(p)).size(SMALL).color(t.muted));
                        });
                        for o in p["others"].as_array().into_iter().flatten() {
                            muted(ui, &format!("{} {}", if o["agrees"] == json!(true) { "Says the same:" } else { "Says otherwise:" }, st(o, "url")));
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let asking = self.confirm.as_deref() == Some(id.as_str());
                    if button(ui, if asking { Kind::Danger } else { Kind::Ghost }, None, if asking { "Delete for good" } else { "Delete" }).clicked() {
                        if asking { delete = Some(id.clone()); } else { self.confirm = Some(id.clone()); }
                    }
                });
            });
        }
        if found.len() > SHOWN { muted(ui, "Type above to find the rest."); }
        if let Some(id) = delete {
            self.confirm = None;
            self.out.push(post("delete", "/api/knowledge/looked-up/delete", json!({ "id": id })));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_say_how_sure_and_how_old_they_are_and_can_be_found() {
        let mut p = LookedUp::open();
        assert_eq!(p.out.remove(0).route, "/api/knowledge/looked-up");
        p.answer("looked", Ok((200, json!({ "on": true, "entries": [
            { "id": "a", "url": "https://example.org/tower", "title": "Tower", "parts": [{ "digest": "It is 330 m tall.", "read": "2026-12-23", "checkAgain": "", "status": "confirmed" }] },
            { "id": "b", "url": "https://example.org/bridge", "title": "Bridge", "parts": [{ "digest": "It opened in 1937.", "read": "2026-12-01", "checkAgain": "2026-12-08", "due": true, "status": "disputed" }] } ] }))));
        assert_eq!(p.found().len(), 2);
        p.find = "1937".into();
        assert_eq!(st(&p.found()[0], "id"), "b");
        assert_eq!(dates(&p.found()[0]["parts"][0]), "Read 2026-12-01. Due to be checked again since 2026-12-08.");
        assert_eq!((sure("confirmed").1, sure("disputed").1, sure("").1), ("Confirmed", "Disputed", "Unverified"));
        p.answer("delete", Ok((200, json!({ "ok": true }))));
        assert_eq!(p.out.len(), 1, "the list is read again");
        p.answer("delete", Ok((400, json!({ "error": "no such entry" }))));
        assert_eq!(p.note.1, "That did not work: no such entry");
    }
}
