//! Incognito chats and "Sum up and carry on".
//!
//! - An incognito chat (Settings, Chat, Incognito chats; the brain calls it a guest chat) is held in the brain's memory
//!   only. POST /api/guest { start } gives its id, and { end } lets it go once another chat is opened.
//! - "Sum up and carry on" (POST /api/chat/compact) folds the older part of a chat into a short summary. It is offered
//!   above the message box once the chat fills most of the model's memory.
use crate::model::{Fill, MenuAct};
use crate::{enc, ChatPage, ID};
use egui::{Align, Layout, RichText, Ui};
use lightsmith_shell::{Ctx, Reply};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{button, theme, Kind as Btn};
use serde_json::{json, Value};

pub const INCOGNITO: &str = "Incognito chat";
pub const INCOGNITO_DETAIL: &str = "Not saved";
pub const INCOGNITO_LINE: &str = "Nothing in this chat is saved, and memory isn't used. It is gone when you open another chat.";
/// From this share of the memory on, older tool results are cut to fit, so the sum-up is offered.
const OFFER_AT: f32 = 0.7;

#[derive(Default)]
pub struct Extras {
    /// Incognito chats are switched on (`guestChat`).
    pub incognito_on: bool,
    /// The chat being summed up now.
    pub summing: Option<String>,
}

/// The brain's ids for incognito chats start with "guest-".
pub fn is_incognito(id: &str) -> bool { id.starts_with("guest-") }

/// What the menu under a message may offer: in an incognito chat only what keeps nothing.
pub fn allowed(session: &str, menu: Vec<MenuAct>) -> Vec<MenuAct> {
    if !is_incognito(session) { return menu; }
    use MenuAct::*;
    menu.into_iter().filter(|a| matches!(a, Copy | ReadAloud | TryAgain | TryHarder | Edit | Delete | UndoChanges)).collect()
}

/// Whether to offer the sum-up at this fill.
pub fn offer(fill: Option<Fill>) -> bool { fill.is_some_and(|f| f.share() >= OFFER_AT) }

/// What a sum-up did, from the brain's answer.
pub fn summed_line(v: &Value) -> String {
    let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    let (moved, kept) = (n("moved"), n("kept"));
    if moved == 0 { return "This chat is already short. There is nothing to sum up.".into(); }
    let what = format!("{moved} older message{}", if moved == 1 { "" } else { "s" });
    if v.get("summed").and_then(Value::as_bool) == Some(true) { format!("Summed up {what}. The last {kept} stay word for word.") }
    else { format!("Moved {what} out of the chat. The summary is written when the model is next idle. The last {kept} stay word for word.") }
}

impl ChatPage {
    pub(crate) fn load_extras(&self, cx: &Ctx) { cx.spawn(ID, "extras", |b| b.get("/api/harness")); }

    pub fn incognito(&self) -> bool { is_incognito(self.conv.session()) }

    pub fn new_incognito(&mut self, cx: &mut Ctx) {
        if self.conv.busy() { self.say("A reply is still being written here. Wait for it to finish, or stop it, before you start a new chat.", false); return; }
        cx.spawn(ID, "incognito", |b| b.post("/api/guest", &json!({ "start": true })));
    }

    /// Another chat is about to open: the brain lets go of an incognito one.
    pub(crate) fn leave(&self, cx: &Ctx) {
        if !self.incognito() { return; }
        let body = json!({ "end": self.conv.session() });
        cx.spawn(ID, "incognito-end", move |b| b.post("/api/guest", &body));
    }

    pub fn sum_up(&mut self, cx: &mut Ctx) {
        if self.extras.summing.is_some() { return; }
        if self.conv.busy() { self.say("A reply is still being written here. Wait for it to finish, or stop it first.", false); return; }
        let sid = self.conv.session().to_string();
        self.extras.summing = Some(sid.clone());
        self.note = None;
        cx.spawn(ID, format!("sum-up:{sid}"), move |b| {
            let r = b.post("/api/chat/compact", &json!({ "sessionId": sid }))?;
            let history = b.get(&format!("/api/history?session={}", enc(&sid)))?;
            Ok(json!({ "did": r, "history": history }))
        });
    }

    /// The answers to the calls above; any other comes back.
    pub(crate) fn extras_reply(&mut self, r: Reply, cx: &mut Ctx) -> Option<Reply> {
        if let Some(sid) = r.tag.strip_prefix("sum-up:") {
            self.extras.summing = None;
            let here = sid == self.conv.session();
            match r.result {
                Ok(v) if here => {
                    let line = summed_line(&v["did"]);
                    if self.conv.busy() { self.conv.reload = true; } else {
                        self.conv.load_history(&v["history"]);
                        // The last reply's fill was measured before the sum-up: the meter comes back with the next one.
                        self.conv.fill = None;
                        self.editing = None;
                        self.confirm_delete = None;
                        self.stick = true;
                    }
                    self.say(line, false);
                }
                Err(e) if here => self.say(e, true),
                _ => {}
            }
            return None;
        }
        match r.tag.as_str() {
            "extras" => { if let Ok(v) = r.result { self.extras.incognito_on = v.get("guestChat").and_then(Value::as_bool) == Some(true); } }
            "incognito" => match r.result {
                Ok(v) => if let Some(id) = v.get("id").and_then(Value::as_str) {
                    self.open_chat(id, cx);
                    if self.conv.session() == id { self.say(INCOGNITO_LINE, false); }
                },
                Err(e) => self.say(e, true),
            },
            "incognito-end" => {}
            _ => return Some(r),
        }
        None
    }
}

/// Above the message box, once the chat fills most of the memory. True when pressed.
pub(crate) fn sum_up_row(p: &ChatPage, ui: &mut Ui) -> bool {
    let summing = p.extras.summing.as_deref() == Some(p.conv.session());
    if !summing && !offer(p.conv.fill) { return false; }
    let t = theme(ui);
    let mut pressed = false;
    ui.horizontal(|ui| {
        let words = if summing { "Summing up the older part of this chat".to_string() }
            else { format!("This chat fills {}% of the model's memory. Older tool results are cut to make room.", p.conv.fill.map_or(0, |f| (f.share() * 100.0).round() as u64)) };
        ui.label(RichText::new(words).size(SMALL).color(t.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(!summing && !p.conv.busy(), |ui| {
                pressed = button(ui, Btn::Secondary, None, "Sum up and carry on")
                    .on_hover_text("Replaces the older part of this chat with a short summary for the model and keeps the last messages word for word")
                    .clicked();
            });
        });
    });
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incognito_menu_offers_nothing_that_is_kept() {
        let all = vec![MenuAct::Copy, MenuAct::TryAgain, MenuAct::Edit, MenuAct::SaveTest];
        assert_eq!(allowed("main", all.clone()), all);
        assert_eq!(allowed("guest-ab12", all), vec![MenuAct::Copy, MenuAct::TryAgain, MenuAct::Edit]);
    }

    #[test]
    fn a_sum_up_is_offered_from_seventy_percent_and_says_what_it_did() {
        assert!(!offer(None) && !offer(Some(Fill { used: 69, ctx: 100 })) && offer(Some(Fill { used: 70, ctx: 100 })));
        assert_eq!(summed_line(&json!({ "moved": 0, "kept": 4, "summed": false })), "This chat is already short. There is nothing to sum up.");
        assert_eq!(summed_line(&json!({ "moved": 1, "kept": 6, "summed": true })), "Summed up 1 older message. The last 6 stay word for word.");
        assert!(summed_line(&json!({ "moved": 8, "kept": 6, "summed": false })).starts_with("Moved 8 older messages out"));
    }
}
