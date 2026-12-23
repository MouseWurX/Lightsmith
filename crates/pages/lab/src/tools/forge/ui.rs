//! Small form pieces shared by Forge, Multimodal projectors, the Forge console and the Training protocol. Built only
//! from `lightsmith_ui` components and plain egui controls, on the kit's drawing helpers.
use crate::kit::{self, Net};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::Value;

/// A section heading inside a tool.
pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(SPACE[2]);
    let t = widgets::theme(ui);
    ui.label(widgets::strong(text, SUBTITLE).color(t.text));
    ui.add_space(SPACE[0]);
}

/// A sub-heading (a fieldset legend).
pub fn legend(ui: &mut Ui, text: &str) {
    let t = widgets::theme(ui);
    ui.add_space(SPACE[1]);
    ui.label(widgets::strong(text, BODY).color(t.text));
}

/// Body text that wraps.
pub fn para(ui: &mut Ui, text: &str) { ui.label(RichText::new(text).size(BODY)); }

/// A number box with a label. Returns true when the number changed.
pub fn num(ui: &mut Ui, label: &str, v: &mut f64, lo: f64, hi: f64, step: f64) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(BODY));
        let dec = if step.fract() == 0.0 { 0 } else if (step * 10.0).fract() == 0.0 { 1 } else { 2 };
        ui.add(egui::DragValue::new(v).range(lo..=hi).speed(step).fixed_decimals(dec)).changed()
    }).inner
}

/// A number box with a label and a muted hint under it.
pub fn num_hint(ui: &mut Ui, label: &str, v: &mut f64, lo: f64, hi: f64, step: f64, hint: &str) -> bool {
    let c = num(ui, label, v, lo, hi, step);
    if !hint.is_empty() { kit::muted(ui, hint); }
    c
}

/// A one-line text field with a label. Returns true when the text changed.
pub fn text(ui: &mut Ui, label: &str, v: &mut String, hint: &str, max: usize) -> bool {
    ui.horizontal(|ui| {
        if !label.is_empty() { ui.label(RichText::new(label).size(BODY)); }
        let r = ui.add(egui::TextEdit::singleline(v).hint_text(hint).char_limit(max).desired_width(320.0));
        r.changed()
    }).inner
}

/// A many-line text field with a label above it.
pub fn area(ui: &mut Ui, label: &str, v: &mut String, hint: &str, max: usize, rows: usize) -> bool {
    if !label.is_empty() { ui.label(RichText::new(label).size(BODY)); }
    ui.add(egui::TextEdit::multiline(v).hint_text(hint).char_limit(max).desired_rows(rows).desired_width(f32::INFINITY).code_editor()).changed()
}

/// One choice of a radio group: a bold label and a muted hint under it. Returns true when picked.
pub fn radio(ui: &mut Ui, cur: &mut String, value: &str, label: &str, hint: &str) -> bool {
    radio_on(ui, cur, value, label, hint, true)
}

pub fn radio_on(ui: &mut Ui, cur: &mut String, value: &str, label: &str, hint: &str, enabled: bool) -> bool {
    let mut changed = false;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            if ui.radio(cur == value, "").clicked() && cur != value { *cur = value.to_string(); changed = true; }
            ui.vertical(|ui| {
                ui.label(widgets::strong(label, BODY));
                if !hint.is_empty() { kit::muted(ui, hint); }
            });
        });
    });
    changed
}

/// A check box with a bold label and a muted hint under it. Returns true when it flipped.
pub fn tick(ui: &mut Ui, on: &mut bool, label: &str, hint: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        changed = ui.checkbox(on, "").changed();
        ui.vertical(|ui| {
            ui.label(widgets::strong(label, BODY));
            if !hint.is_empty() { kit::muted(ui, hint); }
        });
    });
    changed
}

/// A link-style button (Bob's `class="link"`).
pub fn link(ui: &mut Ui, label: &str) -> bool { widgets::button(ui, Kind::Ghost, None, label).clicked() }
pub fn link_on(ui: &mut Ui, label: &str, enabled: bool) -> bool { kit::act(ui, Kind::Ghost, label, !enabled) }
pub fn primary(ui: &mut Ui, label: &str, enabled: bool) -> bool { kit::act(ui, Kind::Primary, label, !enabled) }
pub fn secondary(ui: &mut Ui, label: &str, enabled: bool) -> bool { kit::act(ui, Kind::Secondary, label, !enabled) }
pub fn danger(ui: &mut Ui, label: &str, enabled: bool) -> bool { kit::act(ui, Kind::Danger, label, !enabled) }

/// A list of problems (red) then notes (muted).
pub fn lines(ui: &mut Ui, problems: &[String], notes: &[String]) {
    for p in problems { kit::error(ui, p); }
    for x in notes { kit::muted(ui, x); }
}

/// A confirmation card: a bold question, what happens, and the two buttons. Returns Some(true) for yes, Some(false)
/// for no. Nothing that costs money or deletes runs without the yes.
pub fn confirm(ui: &mut Ui, question: &str, detail: &str, yes: &str, no: &str, yes_danger: bool) -> Option<bool> {
    let mut out = None;
    kit::card(ui, |ui| {
        ui.label(widgets::strong(question, BODY));
        if !detail.is_empty() { ui.label(RichText::new(detail).size(SMALL)); }
        ui.horizontal(|ui| {
            let y = if yes_danger { danger(ui, yes, true) } else { primary(ui, yes, true) };
            if y { out = Some(true); }
            if link(ui, no) { out = Some(false); }
        });
    });
    out
}

/// A collapsible part that remembers whether it is open, with a chosen default.
pub fn fold_open(ui: &mut Ui, id: &str, label: &str, open: bool, add: impl FnOnce(&mut Ui)) {
    egui::CollapsingHeader::new(RichText::new(label).size(BODY)).id_salt(id).default_open(open).show(ui, add);
}

/// Monospace text that can be selected and copied, in a box of at most `max_h` points.
pub fn pre(ui: &mut Ui, id: &str, text: &str, max_h: f32) {
    egui::ScrollArea::vertical().id_salt(id).max_height(max_h).show(ui, |ui| {
        let mut s = text;
        ui.add(egui::TextEdit::multiline(&mut s).code_editor().desired_width(f32::INFINITY));
    });
}

/// "1 hour" / "2 hours".
pub fn plural(n: f64, one: &str, many: &str) -> String { format!("{} {}", kit::num_text(&Value::from(n)), if n == 1.0 { one } else { many }) }

/// The tag of a call this tool made, as the page tracks it (to run a call that reads a file first, off the drawing thread).
pub fn spawn_tagged(net: &mut Net, tag: &str, f: impl FnOnce(&lightsmith_shell::Brain) -> Result<Value, String> + Send + 'static) {
    let key = format!("{}{}{}", net.tool, kit::SEP, tag);
    net.pending.insert(key.clone());
    net.cx.spawn(crate::PAGE_ID, key, f);
}

/// Pretty JSON text, or the text itself when it is not JSON.
pub fn pretty(v: &Value) -> String {
    match v {
        Value::String(t) => serde_json::from_str::<Value>(t).ok().and_then(|x| serde_json::to_string_pretty(&x).ok()).unwrap_or_else(|| t.clone()),
        Value::Null => String::new(),
        o => serde_json::to_string_pretty(o).unwrap_or_default(),
    }
}

/// Standard base64 (for a picture or sound sent with a question).
pub fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(n >> 18 & 63) as usize] as char);
        out.push(A[(n >> 12 & 63) as usize] as char);
        out.push(if c.len() > 1 { A[(n >> 6 & 63) as usize] as char } else { '=' });
        out.push(if c.len() > 2 { A[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// Bob's plain labels with a standard name (public/lab-names.js), shown with the standard name first.
pub fn proper(plain: &str) -> String {
    let key = plain.trim_end_matches(" (recommended)");
    let t = match key {
        "Make it smaller" => "Quantization",
        "Cut experts" => "MoE expert pruning",
        "Take out the refusal habit" => "Abliteration",
        "Teach a cut brain back" => "Healing fine-tune",
        "Teach it a lesson set" => "Supervised fine-tuning (SFT)",
        "Teach it a way of thinking" => "Reasoning-trace fine-tuning",
        "Mix two brains" => "Model merging",
        "Stack layers" => "Passthrough layer stacking",
        "Fold experts" => "Expert merging",
        "Stitch brains in as experts" => "Branch-Train-MiX",
        "Teach it to need fewer experts" => "Reduced top-k routing fine-tune",
        "Blend two Bobs" => "Shared-parent model blend",
        "An even mix" => "Linear merge (weighted average)",
        "A smooth blend" => "SLERP (spherical interpolation)",
        "Keep what each changed" => "TIES-merging",
        "Add what each learned" => "Task arithmetic",
        "Drop and rescale" => "DARE",
        "Drop, rescale, then vote" => "DARE-TIES",
        "Keep the middle changes" => "Model Breadcrumbs",
        "Light" => "LoRA",
        "Full" => "Full fine-tune",
        "Give it eyes, give it ears" => "Multimodal projector (mmproj) attach and alignment",
        _ => "",
    };
    if t.is_empty() { plain_words(plain) } else { t.to_string() }
}

/// What the method does in plain words (Bob's label), shown under the standard name.
pub fn plain_words(s: &str) -> String {
    s.replace("brains", "models").replace("brain", "model").replace("Brains", "Models").replace("Brain", "Model")
        .replace("Bobs", "models").replace("rented card", "rented GPU").replace("graphics card", "GPU")
        .replace("replicant matrix", "computer")
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
