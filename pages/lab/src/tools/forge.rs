//! Forge. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Forge;

impl Tool for Forge {
    fn id(&self) -> &'static str { "forge" }
    fn title(&self) -> &'static str { "Forge" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "flask" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
