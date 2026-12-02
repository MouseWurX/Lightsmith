//! Best-of-N answers. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Best;

impl Tool for Best {
    fn id(&self) -> &'static str { "best" }
    fn title(&self) -> &'static str { "Best-of-N answers" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "check" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
