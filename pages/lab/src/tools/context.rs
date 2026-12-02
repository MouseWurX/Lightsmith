//! Context length. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Context;

impl Tool for Context {
    fn id(&self) -> &'static str { "context" }
    fn title(&self) -> &'static str { "Context length" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "document" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
