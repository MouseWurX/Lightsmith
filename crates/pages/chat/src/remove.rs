//! Deleting chats from the chat list: Delete on a chat's row (asked once, in the row), or Select to pick several and
//! delete them together. POST /api/chats/delete { ids } moves them to the Recycle Bin (the Trash on Mac and Linux). A
//! chat with a job running or waiting can't be picked, and the brain refuses one too.
use crate::model::{filter_chats, ChatInfo};
use crate::{ChatPage, ID};
use egui::{Align, CornerRadius, Frame, Layout, Margin, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use lightsmith_shell::{Ctx, Reply};
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{button, search, theme, Kind as Btn};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Where a deleted chat goes, by the name this system gives it.
const BIN: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

#[derive(Default)]
pub struct Remove {
    /// The chat whose row asks "Delete this chat?".
    pub asking: Option<String>,
    /// Select is on: a click on a chat picks it instead of opening it.
    pub picking: bool,
    pub picked: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act { Ask(String), Keep, Delete(String), Select, Pick(String), PickAll, DeletePicked, Done }

/// The strings under `key`.
pub(crate) fn ids_in(v: &Value, key: &str) -> Vec<String> {
    v.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

fn count(n: usize) -> String { if n == 1 { "1 chat".into() } else { format!("{n} chats") } }

/// What happened, from the brain's answer: (the line, is a problem).
pub fn deleted_line(v: &Value) -> (String, bool) {
    let gone = ids_in(v, "deleted").len();
    let failed: Vec<&Value> = v.get("failed").and_then(Value::as_array).into_iter().flatten().collect();
    let mut line = if gone > 0 { format!("Moved {} to the {BIN}.", count(gone)) } else { String::new() };
    if let Some(f) = failed.first() {
        if !line.is_empty() { line.push(' '); }
        line.push_str(&format!("{} not deleted. {}", count(failed.len()), f["error"].as_str().unwrap_or("")));
    }
    (line.trim().to_string(), !failed.is_empty())
}

impl ChatPage {
    pub fn remove_act(&mut self, a: Act, cx: &mut Ctx) {
        match a {
            Act::Ask(id) => self.remove.asking = Some(id),
            Act::Keep => self.remove.asking = None,
            Act::Delete(id) => { self.remove.asking = None; self.delete_chats(vec![id], cx); }
            Act::Select => self.remove = Remove { picking: true, ..Default::default() },
            Act::Pick(id) => { if !self.remove.picked.remove(&id) { self.remove.picked.insert(id); } }
            Act::PickAll => { let all = self.pickable(); self.remove.picked.extend(all); }
            Act::DeletePicked => { let ids = std::mem::take(&mut self.remove).picked.into_iter().collect(); self.delete_chats(ids, cx); }
            Act::Done => self.remove = Remove::default(),
        }
    }

    /// What "Select all" picks: the chats the search shows, but not a pinned one or one that is working.
    pub fn pickable(&self) -> Vec<String> {
        filter_chats(&self.chats, &self.search).into_iter()
            .filter(|c| !c.pinned && !self.working.contains(&c.id) && !self.heads.iter().any(|h| h.session == c.id))
            .map(|c| c.id.clone()).collect()
    }

    fn delete_chats(&mut self, ids: Vec<String>, cx: &mut Ctx) {
        if ids.is_empty() { return; }
        cx.spawn(ID, "chats-delete", move |b| b.post("/api/chats/delete", &json!({ "ids": ids })));
    }

    /// These chats are gone: off the list, and when the open one is among them the latest other chat opens.
    pub(crate) fn chats_gone(&mut self, ids: &[String], cx: &mut Ctx) {
        self.chats.retain(|c| !ids.contains(&c.id));
        self.remove.picked.retain(|id| !ids.contains(id));
        if ids.iter().any(|id| id == self.conv.session()) {
            let next = self.chats.iter().filter(|c| !self.heads.iter().any(|h| h.session == c.id)).max_by_key(|c| c.touched).map(|c| c.id.clone());
            match next { Some(id) => self.open_chat(&id, cx), None => self.new_chat(cx) }
        }
        self.load_chats(cx);
    }

    /// The answer to the call above; any other comes back.
    pub(crate) fn remove_reply(&mut self, r: Reply, cx: &mut Ctx) -> Option<Reply> {
        if r.tag != "chats-delete" { return Some(r); }
        match r.result {
            Ok(v) => {
                self.chats_gone(&ids_in(&v, "deleted"), cx);
                // After the next chat opened, which clears the line.
                let (line, problem) = deleted_line(&v);
                self.say(line, problem);
            }
            Err(e) => self.say(e, true),
        }
        None
    }
}

/// The search field with Select beside it; while selecting, what is picked and Delete under it.
pub(crate) fn search_row(p: &mut ChatPage, ui: &mut Ui) -> Option<Act> {
    let mut act = None;
    if !p.remove.picking {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE[0];
            let select = 64.0;
            ui.allocate_ui(Vec2::new(ui.available_width() - select - SPACE[0], CONTROL), |ui| { search(ui, &mut p.search, "Search chats"); });
            if button(ui, Btn::Ghost, None, "Select").on_hover_text("Pick several chats to delete").clicked() { act = Some(Act::Select); }
        });
        return act;
    }
    let t = theme(ui);
    search(ui, &mut p.search, "Search chats");
    let n = p.remove.picked.len();
    ui.horizontal(|ui| {
        ui.label(RichText::new(if n == 0 { "Pick chats".into() } else { format!("{n} selected") }).size(SMALL).color(t.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, Btn::Ghost, None, "Select all").on_hover_text("Every chat shown below, except pinned ones").clicked() { act = Some(Act::PickAll); }
        });
    });
    ui.horizontal(|ui| {
        if n > 0 && button(ui, Btn::Danger, None, &format!("Delete {}", count(n))).on_hover_text(format!("Moves them to the {BIN}")).clicked() { act = Some(Act::DeletePicked); }
        if button(ui, Btn::Ghost, None, "Cancel").clicked() { act = Some(Act::Done); }
    });
    act
}

/// At the right of a chat's second line: Delete on the open chat and the one under the pointer, or a tick box while
/// selecting (there the whole row picks).
pub(crate) fn on_row(ui: &mut Ui, r: &Response, c: &ChatInfo, picking: bool, on: bool) -> Option<Act> {
    let t = theme(ui);
    // The middle of the row's second line, at its right end.
    let end = r.rect.right_bottom() - Vec2::new(SPACE[2], SPACE[1] + ui.spacing().interact_size.y / 2.0);
    let ending = |size: Vec2| Rect::from_min_size(end - Vec2::new(size.x, size.y / 2.0), size);
    if picking {
        let b = ending(Vec2::splat(ICON_SMALL));
        let (fill, line) = if on { (t.accent, t.accent) } else { (egui::Color32::TRANSPARENT, t.muted) };
        ui.painter().rect(b, CornerRadius::same(3), fill, Stroke::new(1.0_f32, line), StrokeKind::Inside);
        if on { if let Some(img) = icon(ui.ctx(), "check", ICON_SMALL, t.on_accent) { img.paint_at(ui, b); } }
        return r.clicked().then(|| Act::Pick(c.id.clone()));
    }
    if !on && !ui.rect_contains_pointer(r.rect) { return None; }
    let id = ui.id().with(("delete-chat", &c.id));
    let words = ui.painter().layout_no_wrap("Delete".into(), egui::FontId::proportional(CAPTION), t.muted);
    let at = ending(words.size());
    let d = ui.interact(at.expand2(Vec2::new(SPACE[1], SPACE[0])), id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    d.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Delete {}", c.title)));
    let color = if d.hovered() || d.has_focus() { t.danger } else { t.muted };
    ui.painter().galley_with_override_text_color(at.min, words, color);
    d.clicked().then(|| Act::Ask(c.id.clone()))
}

/// The row of a chat about to be deleted.
pub(crate) fn ask(ui: &mut Ui, c: &ChatInfo) -> Option<Act> {
    let t = theme(ui);
    let mut act = None;
    Frame::new().fill(t.surface2).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(&c.title).size(BODY).color(t.text)).truncate().selectable(false));
        ui.label(RichText::new(format!("Move this chat to the {BIN}?")).size(CAPTION).color(t.muted));
        ui.horizontal(|ui| {
            if button(ui, Btn::Danger, None, "Delete").clicked() { act = Some(Act::Delete(c.id.clone())); }
            if button(ui, Btn::Ghost, None, "Cancel").clicked() { act = Some(Act::Keep); }
        });
    });
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_what_went_and_what_stayed() {
        assert_eq!(deleted_line(&json!({ "deleted": ["a"], "failed": [] })), (format!("Moved 1 chat to the {BIN}."), false));
        assert_eq!(deleted_line(&json!({ "deleted": ["a", "b"], "failed": [{ "id": "c", "error": "It is still working." }] })), (format!("Moved 2 chats to the {BIN}. 1 chat not deleted. It is still working."), true));
        assert_eq!(deleted_line(&json!({ "deleted": [], "failed": [{ "id": "c", "error": "No." }] })).0, "1 chat not deleted. No.");
    }
}
