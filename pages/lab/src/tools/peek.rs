//! Expert inspection. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Peek;

impl Tool for Peek {
    fn id(&self) -> &'static str { "peek" }
    fn title(&self) -> &'static str { "Expert inspection" }
    fn group(&self) -> Group { Group::Inside }
    fn icon(&self) -> &'static str { "research" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
