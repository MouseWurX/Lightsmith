//! Overview. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Overview;

impl Tool for Overview {
    fn id(&self) -> &'static str { "overview" }
    fn title(&self) -> &'static str { "Overview" }
    fn group(&self) -> Group { Group::Home }
    fn icon(&self) -> &'static str { "flask" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
