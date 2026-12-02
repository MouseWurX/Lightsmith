//! Router statistics. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Usage;

impl Tool for Usage {
    fn id(&self) -> &'static str { "usage" }
    fn title(&self) -> &'static str { "Router statistics" }
    fn group(&self) -> Group { Group::Inside }
    fn icon(&self) -> &'static str { "chart" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
