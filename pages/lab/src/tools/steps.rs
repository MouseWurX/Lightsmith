//! Steps and pipelines. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Steps;

impl Tool for Steps {
    fn id(&self) -> &'static str { "steps" }
    fn title(&self) -> &'static str { "Steps and pipelines" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "routines" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
