//! Activation monitor. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Watch;

impl Tool for Watch {
    fn id(&self) -> &'static str { "watch" }
    fn title(&self) -> &'static str { "Activation monitor" }
    fn group(&self) -> Group { Group::Inside }
    fn icon(&self) -> &'static str { "screen" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
