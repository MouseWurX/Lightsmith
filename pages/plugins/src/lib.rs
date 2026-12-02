//! Lightsmith's plugin catalog: browse, install, remove; installed plugins add their own pages
use lightsmith_shell::{Ctx, Page, Slot};

#[derive(Default)]
pub struct PluginsPage;

impl PluginsPage {
    pub fn new() -> Self { Self }
}

impl Page for PluginsPage {
    fn id(&self) -> &'static str { "plugins" }
    fn title(&self) -> &'static str { "Plugins" }
    fn icon(&self) -> &'static str { "puzzle" }
    fn slot(&self) -> Slot { Slot::Footer }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Ctx) {
        lightsmith_ui::widgets::heading(ui, "Plugins");
        ui.label("This page is being built.");
    }
}
