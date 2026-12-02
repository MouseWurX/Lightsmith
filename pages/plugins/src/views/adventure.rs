//! Placeholder; being built.
use crate::spec::PageSpec;
use lightsmith_shell::{Ctx, Page};

pub struct AdventureView { spec: PageSpec }

impl AdventureView {
    pub fn new(spec: PageSpec) -> Self { AdventureView { spec } }
}

impl Page for AdventureView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Ctx) {
        lightsmith_ui::widgets::heading(ui, self.spec.title);
    }
}
