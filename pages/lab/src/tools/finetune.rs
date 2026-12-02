//! Fine-tuning. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Finetune;

impl Tool for Finetune {
    fn id(&self) -> &'static str { "finetune" }
    fn title(&self) -> &'static str { "Fine-tuning" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "pen" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
