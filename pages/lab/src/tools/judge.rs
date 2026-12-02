//! Pairwise evaluation. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Judge;

impl Tool for Judge {
    fn id(&self) -> &'static str { "judge" }
    fn title(&self) -> &'static str { "Pairwise evaluation" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "users" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
