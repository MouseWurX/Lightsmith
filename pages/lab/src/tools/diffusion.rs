//! Diffusion models. Placeholder: being ported from Bob's Lab.
use crate::kit::{self, Group, Net, Tool};
use serde_json::Value;

#[derive(Default)]
pub struct Diffusion;

impl Tool for Diffusion {
    fn id(&self) -> &'static str { "diffusion" }
    fn title(&self) -> &'static str { "Diffusion models" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "palette" }
    fn show(&mut self, ui: &mut egui::Ui, _net: &mut Net, _lab: &Value) { kit::muted(ui, "This tool is being built."); }
}
