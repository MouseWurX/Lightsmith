//! Multimodal projectors. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Senses;

impl Tool for Senses {
    fn id(&self) -> &'static str { "senses" }
    fn title(&self) -> &'static str { "Multimodal projectors" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "image" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
