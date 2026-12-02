//! Lightsmith's chat page: conversation list, messages, cards, composer
use lightsmith_shell::{Ctx, Page, Slot};

#[derive(Default)]
pub struct ChatPage;

impl ChatPage {
    pub fn new() -> Self { Self }
}

impl Page for ChatPage {
    fn id(&self) -> &'static str { "chat" }
    fn title(&self) -> &'static str { "Chat" }
    fn icon(&self) -> &'static str { "talk" }
    fn slot(&self) -> Slot { Slot::Main }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Ctx) {
        lightsmith_ui::widgets::heading(ui, "Chat");
        ui.label("This page is being built.");
    }
}
