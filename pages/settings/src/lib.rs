//! Lightsmith's settings page and first-run setup, connected to the brain's settings.
//! For now: the settings screen from lightsmith-ui with the catalog's defaults, not yet read from or saved to the brain.
use lightsmith_shell::{Ctx, Page, Slot};
use lightsmith_ui::screens::{catalog, Settings};

pub struct SettingsPage { screen: Settings }

impl SettingsPage {
    pub fn new() -> Self { SettingsPage { screen: Settings::new(catalog()) } }
}

impl Default for SettingsPage { fn default() -> Self { Self::new() } }

impl Page for SettingsPage {
    fn id(&self) -> &'static str { "settings" }
    fn title(&self) -> &'static str { "Settings" }
    fn icon(&self) -> &'static str { "settings" }
    fn slot(&self) -> Slot { Slot::Footer }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Ctx) { self.screen.show(ui); }
}
