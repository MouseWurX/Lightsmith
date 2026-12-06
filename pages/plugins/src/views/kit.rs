//! Small drawing helpers shared by the Adventure and Journey views, built only from `lightsmith_ui` widgets and tokens,
//! plus `plain`, which keeps emoji out of text that comes from the brain.
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, strong, Kind};
use serde_json::Value;

/// Text from the brain without emoji (Bob's page has them; Lightsmith never shows them). Also drops the joiners and
/// variation selectors that only make sense beside an emoji, and squeezes the spaces left behind.
pub fn plain(s: &str) -> String {
    let kept: String = s.chars().filter(|&c| !is_emoji(c)).collect();
    let mut out = String::with_capacity(kept.len());
    for line in kept.split('\n') {
        if !out.is_empty() {
            out.push('\n');
        }
        let words: Vec<&str> = line.split(' ').filter(|w| !w.is_empty()).collect();
        out.push_str(&words.join(" "));
    }
    out.trim().to_string()
}

fn is_emoji(c: char) -> bool {
    matches!(c as u32,
        0x1F000..=0x1FAFF   // pictographs, emoticons, transport, symbols and pictographs extended
        | 0x2600..=0x27BF   // miscellaneous symbols and dingbats (hearts, swords, stars)
        | 0x2B00..=0x2BFF   // arrows and stars used as emoji
        | 0x2300..=0x23FF   // technical symbols used as emoji (hourglass, play, pause)
        | 0xFE00..=0xFE0F   // variation selectors
        | 0x200D            // zero-width joiner
        | 0x20E3            // keycap
        | 0xE0020..=0xE007F // tag characters
    )
}

/// A text field of the value at `key` in `v`, or "".
pub fn s<'a>(v: &'a Value, key: &str) -> &'a str { v.get(key).and_then(Value::as_str).unwrap_or("") }
/// A whole number at `key`, or `or`.
pub fn n(v: &Value, key: &str, or: i64) -> i64 { v.get(key).and_then(Value::as_i64).or_else(|| v.get(key).and_then(Value::as_f64).map(|f| f as i64)).unwrap_or(or) }
/// The list at `key`, or an empty one.
pub fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] { v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) }

/// "1 scene", "3 scenes".
pub fn count(k: i64, one: &str, many: &str) -> String { format!("{k} {}", if k == 1 { one } else { many }) }

/// A first letter in capitals ("fighter" -> "Fighter").
pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A card: the surface with a border and the panel radius, a title in the strong face, then `body`.
pub fn panel(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let t = widgets::theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::same(SPACE[3] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(strong(title, SUBTITLE).color(t.text));
                ui.add_space(SPACE[1]);
            }
            body(ui);
        });
    ui.add_space(SPACE[2]);
}

pub fn text(ui: &mut Ui, s: &str) { let t = widgets::theme(ui); ui.label(RichText::new(s).size(BODY).color(t.text)); }
pub fn muted(ui: &mut Ui, s: &str) { let t = widgets::theme(ui); ui.label(RichText::new(s).size(SMALL).color(t.muted)); }
pub fn label_strong(ui: &mut Ui, s: &str) { let t = widgets::theme(ui); ui.label(strong(s, BODY).color(t.text)); }
/// A message the person must see (an error, a refusal): danger colour, body size.
pub fn alert(ui: &mut Ui, s: &str) { let t = widgets::theme(ui); ui.label(RichText::new(s).size(BODY).color(t.danger)); }
/// A small sub-heading inside a card.
pub fn sub(ui: &mut Ui, s: &str) {
    let t = widgets::theme(ui);
    ui.add_space(SPACE[1]);
    ui.label(strong(s, SMALL).color(t.muted));
    ui.add_space(SPACE[0]);
}

/// A text box in the same frame as the search field. `rows` > 1 makes it multi-line.
pub fn field(ui: &mut Ui, value: &mut String, hint: &str, rows: usize, limit: usize) -> egui::Response {
    let t = widgets::theme(ui);
    Frame::new().fill(t.surface2).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::symmetric(SPACE[1] as i8, 6)).show(ui, |ui| {
            let edit = if rows > 1 { egui::TextEdit::multiline(value).desired_rows(rows) } else { egui::TextEdit::singleline(value) };
            ui.add(edit.hint_text(hint.to_string()).char_limit(limit).frame(Frame::NONE).desired_width(f32::INFINITY))
        }).inner
}

/// A row of choices, one of which is picked: the picked one is a primary button, the rest secondary. Returns the id
/// clicked, if any.
pub fn choices<'a>(ui: &mut Ui, items: impl IntoIterator<Item = (&'a str, String)>, picked: &str) -> Option<String> {
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(SPACE[1], SPACE[1]);
        for (id, name) in items {
            let kind = if id == picked { Kind::Primary } else { Kind::Secondary };
            if widgets::button(ui, kind, None, &name).clicked() {
                out = Some(id.to_string());
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plain_drops_emoji_and_keeps_words() {
        assert_eq!(plain("\u{1F3B2} The game master is thinking"), "The game master is thinking");
        assert_eq!(plain("Earned: \u{2B50} a badge \u{1F3C5}"), "Earned: a badge");
        assert_eq!(plain("line one\n\u{2694}\u{FE0F} line two"), "line one\nline two");
        assert_eq!(plain("Caf\u{e9} na\u{ef}ve, 3-2"), "Caf\u{e9} na\u{ef}ve, 3-2");
    }

    #[test]
    fn readers_fall_back() {
        let v = json!({ "a": "x", "b": 2, "c": 2.9, "l": [1, 2] });
        assert_eq!((s(&v, "a"), s(&v, "z")), ("x", ""));
        assert_eq!((n(&v, "b", 0), n(&v, "c", 0), n(&v, "z", 7)), (2, 2, 7));
        assert_eq!((list(&v, "l").len(), list(&v, "z").len()), (2, 0));
        assert_eq!((count(1, "scene", "scenes"), count(3, "scene", "scenes")), ("1 scene".to_string(), "3 scenes".to_string()));
        assert_eq!((cap("fighter"), cap("")), ("Fighter".to_string(), String::new()));
    }
}
