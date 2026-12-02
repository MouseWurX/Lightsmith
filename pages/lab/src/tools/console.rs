//! Forge console. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Console;

impl Tool for Console {
    fn id(&self) -> &'static str { "console" }
    fn title(&self) -> &'static str { "Forge console" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "code" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
