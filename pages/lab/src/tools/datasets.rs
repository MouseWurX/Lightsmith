//! Datasets. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Datasets;

impl Tool for Datasets {
    fn id(&self) -> &'static str { "datasets" }
    fn title(&self) -> &'static str { "Datasets" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "books" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
