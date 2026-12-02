//! Model builder. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Build;

impl Tool for Build {
    fn id(&self) -> &'static str { "build" }
    fn title(&self) -> &'static str { "Model builder" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "cube" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
