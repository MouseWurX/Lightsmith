//! Inference speed. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Turbo;

impl Tool for Turbo {
    fn id(&self) -> &'static str { "turbo" }
    fn title(&self) -> &'static str { "Inference speed" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "timer" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
