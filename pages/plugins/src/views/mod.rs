//! The views plugin pages can name ("view" in a page file). Each is a full `Page` built from a `PageSpec`.
//! A view never reads the real computer at start; it talks to the brain through `Ctx::spawn` only.
use crate::spec::PageSpec;
use lightsmith_shell::{Ctx, Page};

pub mod adventure;
pub mod automations;
pub mod copilot;
pub mod everyday;
pub mod gamemacros;
pub mod games;
pub mod journey;

/// Views this Lightsmith can draw.
pub const KNOWN: &[&str] = &["games", "adventure", "journey", "sc-copilot", "everyday", "automations", "game-macros"];

pub fn make(spec: PageSpec) -> Box<dyn Page> {
    match spec.view.as_str() {
        "games" => Box::new(games::GamesView::new(spec)),
        "adventure" => Box::new(adventure::AdventureView::new(spec)),
        "journey" => Box::new(journey::JourneyView::new(spec)),
        "sc-copilot" => Box::new(copilot::CopilotView::new(spec)),
        "everyday" => Box::new(everyday::EverydayView::new(spec)),
        "automations" => Box::new(automations::AutomationsView::new(spec)),
        "game-macros" => Box::new(gamemacros::GameMacrosView::new(spec)),
        _ => Box::new(Unknown(spec)),
    }
}

/// A page whose view this Lightsmith doesn't have.
pub struct Unknown(pub PageSpec);

impl Page for Unknown {
    fn id(&self) -> &'static str { self.0.id }
    fn title(&self) -> &'static str { self.0.title }
    fn icon(&self) -> &'static str { self.0.icon }
    fn removable(&self) -> bool { true }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Ctx) {
        lightsmith_ui::widgets::heading(ui, self.0.title);
        ui.label(format!("{} needs a newer version of Lightsmith to show this page (view \"{}\").", self.0.plugin_name, self.0.view));
    }
}
