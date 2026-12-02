//! Full-size import. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct FullSize;

impl Tool for FullSize {
    fn id(&self) -> &'static str { "fullsize" }
    fn title(&self) -> &'static str { "Full-size import" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "download" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
