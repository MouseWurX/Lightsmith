//! System prompt sandbox. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Guard;

impl Tool for Guard {
    fn id(&self) -> &'static str { "guard" }
    fn title(&self) -> &'static str { "System prompt sandbox" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "lock" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
