//! Protocols. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Protocol;

impl Tool for Protocol {
    fn id(&self) -> &'static str { "protocol" }
    fn title(&self) -> &'static str { "Protocols" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "document" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
