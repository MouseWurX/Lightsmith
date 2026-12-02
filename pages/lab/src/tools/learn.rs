//! Experiments. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Learn;

impl Tool for Learn {
    fn id(&self) -> &'static str { "learn" }
    fn title(&self) -> &'static str { "Experiments" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "thought" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
