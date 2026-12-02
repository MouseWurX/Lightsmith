//! Lightsmith's plugins: the catalog, install, update and remove, and the pages installed plugins add to the rail.
#[path = "../../../core/src/plugins.rs"]
pub mod rules;
pub mod spec;
pub mod store;
pub mod views;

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
    }
}
