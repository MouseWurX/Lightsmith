//! Quantization ladder. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Ladder;

impl Tool for Ladder {
    fn id(&self) -> &'static str { "ladder" }
    fn title(&self) -> &'static str { "Quantization ladder" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "chart" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
