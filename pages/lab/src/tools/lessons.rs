//! Lessons. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Lessons;

impl Tool for Lessons {
    fn id(&self) -> &'static str { "lessons" }
    fn title(&self) -> &'static str { "Lessons" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "books" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
