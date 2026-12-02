//! Job queue. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Queue;

impl Tool for Queue {
    fn id(&self) -> &'static str { "queue" }
    fn title(&self) -> &'static str { "Job queue" }
    fn group(&self) -> Group { Group::Home }
    fn icon(&self) -> &'static str { "hourglass" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
