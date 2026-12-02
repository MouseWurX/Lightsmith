//! Lightsmith's Lab page, with Forge and the other tools as sub-items
use lightsmith_shell::{Ctx, Page, Slot};

#[derive(Default)]
pub struct LabPage;

impl LabPage {
    pub fn new() -> Self { Self }
}

impl Page for LabPage {
    fn id(&self) -> &'static str { "lab" }
    fn title(&self) -> &'static str { "Lab" }
    fn icon(&self) -> &'static str { "flask" }
    fn slot(&self) -> Slot { Slot::Main }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Ctx) {
        lightsmith_ui::widgets::heading(ui, "Lab");
        ui.label("This page is being built.");
    }
}
