//! Lightsmith's Tools page and Routines page.
//!
//! Tools (Bob's "Hands" section) lists what the assistant may work with: allowed folders, saved commands, recent file
//! jobs, custom tools and tool packs, connected apps (MCP servers) and schedules. The on/off switches for each kind of
//! tool stay in Settings, Tools and permissions; this page manages the things those switches act on.
//!
//! Routines lists the routines, shows their runs and versions, approves and rolls them back, and edits their steps.
//!
//! Both pages talk to the brain's existing routes only (`/api/hands*`, `/api/routines`) and never block the drawing
//! thread: every call goes through [`lightsmith_shell::Ctx::spawn`].
pub mod graph;
pub mod routines;
pub mod tools;

pub use routines::RoutinesPage;
pub use tools::ToolsPage;

use egui::{Frame, Margin, RichText, Stroke, Ui};
use lightsmith_shell::Ctx;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, Status};
use serde_json::Value;
use std::collections::HashSet;

/// Calls in flight for one page, by tag, so a button can't send the same call twice and tests can wait for quiet.
#[derive(Default)]
pub struct Calls {
    pending: HashSet<String>,
}

impl Calls {
    pub fn len(&self) -> usize { self.pending.len() }
    pub fn is_empty(&self) -> bool { self.pending.is_empty() }
    pub fn busy(&self, tag: &str) -> bool { self.pending.contains(tag) }
    /// Any call whose tag starts with `prefix` (a whole group, such as every MCP server call).
    pub fn busy_with(&self, prefix: &str) -> bool { self.pending.iter().any(|t| t.starts_with(prefix)) }
    pub fn done(&mut self, tag: &str) { self.pending.remove(tag); }
    /// Marks a call the page spawned itself as in flight. False when one with that tag already is.
    pub fn mark(&mut self, tag: &str) -> bool { self.pending.insert(tag.to_string()) }

    /// GET `path` in the background. Answers that carry `{ error }` arrive as errors.
    pub fn get(&mut self, cx: &Ctx, page: &'static str, tag: &str, path: &str) {
        if !self.pending.insert(tag.to_string()) {
            return;
        }
        let path = path.to_string();
        cx.spawn(page, tag, move |b| b.get(&path).and_then(error_of));
    }

    /// POST `body` to `path` in the background.
    pub fn post(&mut self, cx: &Ctx, page: &'static str, tag: &str, path: &str, body: Value) {
        if !self.pending.insert(tag.to_string()) {
            return;
        }
        let path = path.to_string();
        cx.spawn(page, tag, move |b| b.post(&path, &body).and_then(error_of));
    }
}

fn error_of(v: Value) -> Result<Value, String> {
    match v.get("error").and_then(Value::as_str) {
        Some(e) if !e.is_empty() => Err(e.to_string()),
        _ => Ok(v),
    }
}

/// Error text for the page: the brain's own words, except the connection failure, which is said in the app's voice.
pub fn error_words(e: &str) -> String {
    if e.starts_with("Can't reach") {
        "The assistant service is not reachable. Lightsmith reconnects when it is back.".into()
    } else {
        e.to_string()
    }
}

/// The time now in milliseconds since 1970 (the page's clock; logic functions take it as an argument).
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// "Just now", "5 min ago", "3 h ago", "Yesterday", "4 days ago", or for a time ahead "in 5 min", "in 3 h",
/// "in 2 days". Empty for 0.
pub fn when(now: u64, at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    if at > now + 30_000 {
        let m = (at - now).div_ceil(60_000);
        return match m {
            0..=59 => format!("in {m} min"),
            60..=2879 => format!("in {} h", m / 60),
            _ => format!("in {} days", m / 1440),
        };
    }
    let m = now.saturating_sub(at) / 60_000;
    match m {
        0 => "Just now".into(),
        1..=59 => format!("{m} min ago"),
        60..=1439 => format!("{} h ago", m / 60),
        1440..=2879 => "Yesterday".into(),
        2880..=20159 => format!("{} days ago", m / 1440),
        _ => format!("{} weeks ago", m / 10080),
    }
}

/// A number from JSON that may be a number or a numeric string; 0 when absent.
pub fn num(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().map(|f| f.max(0.0) as u64).unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<f64>().map(|f| f.max(0.0) as u64).unwrap_or(0),
        _ => 0,
    }
}

/// A string field, or "".
pub fn text<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(Value::as_str).unwrap_or("") }

/// A list field, or an empty slice.
pub fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] { v.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) }

/// A rounded panel holding rows.
pub fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::symmetric(0, SPACE[0] as i8))
        .show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); });
}

/// One row in a card: name and detail lines on the left, controls on the right (right to left).
pub fn row(ui: &mut Ui, name: &str, lines: &[String], right: impl FnOnce(&mut Ui)) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    Frame::new().inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let right_w = 460.0_f32.min(ui.available_width() * 0.55);
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - right_w - SPACE[3]).max(120.0));
                ui.label(RichText::new(name).size(BODY).color(t.text));
                for l in lines.iter().filter(|l| !l.is_empty()) {
                    ui.label(RichText::new(l).size(SMALL).color(t.muted));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
        });
    });
}

/// A status badge that keeps its own height inside a right-to-left row (a bare badge stretches to the row).
pub fn pill(ui: &mut Ui, s: Status, word: &str) {
    let w = ui.painter().layout_no_wrap(word.to_string(), egui::FontId::proportional(CAPTION), egui::Color32::WHITE).size().x;
    ui.allocate_ui_with_layout(egui::vec2(w + 36.0, 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| { badge(ui, s, word); });
}

/// A line of muted text inside a card (an empty list, a hint).
pub fn hint(ui: &mut Ui, words: &str) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    Frame::new().inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
        ui.label(RichText::new(words).size(SMALL).color(t.muted));
    });
}

/// The page's last outcome: a dot and a word, then the sentence.
pub fn note_line(ui: &mut Ui, note: &Option<(Status, String)>) {
    if let Some((s, words)) = note {
        let t = lightsmith_ui::theme_of(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            badge(ui, *s, match s { Status::Ok => "Done", Status::Bad => "Failed", Status::Warn => "Note", Status::Busy => "Working", Status::Off => "Note" });
            ui.label(RichText::new(words).size(SMALL).color(t.text));
        });
        ui.add_space(SPACE[1]);
    }
}

/// A labelled one-line text field that fills the width.
pub fn field(ui: &mut Ui, label: &str, value: &mut String, hint_text: &str) -> egui::Response {
    let t = lightsmith_ui::theme_of(ui.ctx());
    ui.label(RichText::new(label).size(SMALL).color(t.muted));
    ui.add(egui::TextEdit::singleline(value).hint_text(hint_text).desired_width(f32::INFINITY))
}

/// A labelled multi-line text field that fills the width.
pub fn field_multi(ui: &mut Ui, label: &str, value: &mut String, hint_text: &str, rows: usize) -> egui::Response {
    let t = lightsmith_ui::theme_of(ui.ctx());
    ui.label(RichText::new(label).size(SMALL).color(t.muted));
    ui.add(egui::TextEdit::multiline(value).hint_text(hint_text).desired_rows(rows).desired_width(f32::INFINITY))
}

/// Lines typed one per row, trimmed, blanks dropped (command arguments).
pub fn lines_of(s: &str) -> Vec<String> { s.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect() }

/// A pasted path with the quotes and invisible marks people paste with taken off (Bob's cleanPath).
pub fn clean_path(s: &str) -> String {
    let s: String = s.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')).collect();
    s.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string()
}

/// Section tabs across the top of a page. Returns the index clicked, if any.
pub fn tabs(ui: &mut Ui, names: &[&str], front: usize) -> Option<usize> {
    let t = lightsmith_ui::theme_of(ui.ctx());
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE[1];
        for (i, n) in names.iter().enumerate() {
            let on = i == front;
            let r = Frame::new()
                .fill(if on { t.surface2 } else { egui::Color32::TRANSPARENT })
                .stroke(Stroke::new(1.0_f32, if on { t.border } else { egui::Color32::TRANSPARENT }))
                .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
                .inner_margin(Margin::symmetric(SPACE[2] as i8, 6))
                .show(ui, |ui| ui.label(RichText::new(*n).size(BODY).color(if on { t.text } else { t.muted })))
                .response
                .interact(egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if r.clicked() {
                out = Some(i);
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_reads_past_and_future() {
        let now = 10_000_000_000;
        assert_eq!(when(now, 0), "");
        assert_eq!(when(now, now), "Just now");
        assert_eq!(when(now, now - 5 * 60_000), "5 min ago");
        assert_eq!(when(now, now - 3 * 3_600_000), "3 h ago");
        assert_eq!(when(now, now - 30 * 3_600_000), "Yesterday");
        assert_eq!(when(now, now + 5 * 60_000), "in 5 min");
        assert_eq!(when(now, now + 3 * 3_600_000), "in 3 h");
        assert_eq!(when(now, now + 3 * 86_400_000), "in 3 days");
    }

    #[test]
    fn pasted_paths_lose_quotes_and_marks() {
        assert_eq!(clean_path("  \"C:\\Users\\a b\\Pictures\"\u{200e} "), "C:\\Users\\a b\\Pictures");
        assert_eq!(clean_path("'/home/x'"), "/home/x");
    }

    #[test]
    fn arguments_are_one_per_line() {
        assert_eq!(lines_of(" run \n\n --release\n"), vec!["run", "--release"]);
    }
}
