//! Benchmarks. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Evals;

impl Tool for Evals {
    fn id(&self) -> &'static str { "evals" }
    fn title(&self) -> &'static str { "Benchmarks" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "chart" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
