// The components from the spec, each defined once: button (primary, secondary, ghost, danger), switch, badge, setting
// row, connector row, section heading, search field and the wizard card. Screens are built only from these.
use crate::icons::icon;
use crate::tokens::*;
use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { Primary, Secondary, Ghost, Danger }

pub fn theme(ui: &Ui) -> Theme { crate::theme_of(ui.ctx()) }

/// Text in the semibold face (titles, headings, the selected section).
pub fn strong(text: &str, size: f32) -> RichText { RichText::new(text).font(egui::FontId::new(size, egui::FontFamily::Name("strong".into()))) }

/// A button that names its action ("Download 4.2 GB", "Connect"), with an optional icon before the words.
pub fn button(ui: &mut Ui, kind: Kind, icon_name: Option<&str>, label: &str) -> Response {
    let t = theme(ui);
    let (fill, text, stroke) = match kind {
        Kind::Primary => (t.accent, t.on_accent, Stroke::NONE),
        Kind::Secondary => (t.surface2, t.text, Stroke::new(1.0_f32, t.border)),
        Kind::Ghost => (Color32::TRANSPARENT, t.text, Stroke::NONE),
        Kind::Danger => (t.danger, Color32::WHITE, Stroke::NONE),
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(BODY), text);
    let icon_w = if icon_name.is_some() { ICON_SMALL + SPACE[1] } else { 0.0 };
    let size = Vec2::new(galley.size().x + icon_w + SPACE[2] * 2.0, CONTROL);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hover = resp.hovered() && ui.is_enabled();
        let fill = if hover { if kind == Kind::Ghost { t.surface2 } else { fill.gamma_multiply(0.88) } } else { fill };
        let p = ui.painter();
        p.rect(rect, CornerRadius::same(RADIUS_CONTROL), fill, stroke, StrokeKind::Inside);
        if resp.has_focus() { p.rect_stroke(rect.expand(2.0), CornerRadius::same(RADIUS_CONTROL + 2), Stroke::new(2.0_f32, t.accent), StrokeKind::Outside); }
        let mut x = rect.left() + SPACE[3];
        if let Some(n) = icon_name {
            if let Some(img) = icon(ui.ctx(), n, ICON_SMALL, text) {
                img.paint_at(ui, egui::Rect::from_min_size(egui::pos2(x, rect.center().y - ICON_SMALL / 2.0), Vec2::splat(ICON_SMALL)));
            }
            x += icon_w;
        }
        ui.painter().galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, text);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An on/off switch. Returns the response; `on` flips when it is clicked.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let t = theme(ui);
    let size = Vec2::new(36.0, 20.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, ""));
    if ui.is_rect_visible(rect) {
        // How far along the knob is. Animations off (reduced motion) makes this jump.
        let k = ui.ctx().animate_bool_responsive(resp.id, *on);
        let p = ui.painter();
        let track = if *on { t.accent } else { t.border };
        p.rect(rect, CornerRadius::same(10), track, Stroke::NONE, StrokeKind::Inside);
        let r = 7.0;
        let cx = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), k);
        p.circle_filled(egui::pos2(cx, rect.center().y), r, if *on { t.on_accent } else { t.surface });
        if resp.has_focus() { p.rect_stroke(rect.expand(2.0), CornerRadius::same(12), Stroke::new(2.0_f32, t.accent), StrokeKind::Outside); }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Status { Ok, Warn, Bad, #[default] Off, Busy }

/// Status is always a coloured dot plus a word ("Connected", "Failed"), never colour alone.
pub fn badge(ui: &mut Ui, s: Status, word: &str) -> Response {
    let t = theme(ui);
    let c = match s { Status::Ok => t.success, Status::Warn => t.warning, Status::Bad => t.danger, Status::Off => t.muted, Status::Busy => t.accent };
    // Drawn by hand at the size of its words, so it never stretches across a row, and the dot comes first even inside
    // a right-to-left row. Long words wrap within the space there is.
    let (pad_x, pad_y, dot, gap) = (8.0, 2.0, 8.0, SPACE[0] + 2.0);
    let room = (ui.available_width() - pad_x * 2.0 - dot - gap).max(40.0);
    let galley = ui.painter().layout(word.to_string(), egui::FontId::proportional(CAPTION), t.text, room);
    let size = Vec2::new(galley.size().x + pad_x * 2.0 + dot + gap, galley.size().y.max(dot) + pad_y * 2.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(255), t.surface2);
        let first_line = rect.top() + pad_y + galley.rows.first().map(|r| r.rect().height()).unwrap_or(dot) / 2.0;
        p.circle_filled(egui::pos2(rect.left() + pad_x + dot / 2.0, first_line), 3.5, c);
        p.galley(egui::pos2(rect.left() + pad_x + dot + gap, rect.top() + pad_y), galley, t.text);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, word));
    resp
}

/// A thin line between rows in a card.
pub fn divider(ui: &mut Ui) {
    let t = theme(ui);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, t.border));
}

/// A section heading in a settings page.
pub fn heading(ui: &mut Ui, text: &str) {
    let t = theme(ui);
    ui.add_space(SPACE[3]);
    ui.label(strong(text, SMALL).color(t.muted));
    ui.add_space(SPACE[1]);
}

/// One setting: label and one-sentence description on the left, its control on the right.
pub fn setting_row<R>(ui: &mut Ui, label: &str, description: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    let t = theme(ui);
    let mut out = None;
    Frame::new().inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let right = 220.0_f32.min(ui.available_width() * 0.4);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - right - SPACE[3]);
                ui.label(RichText::new(label).size(BODY).color(t.text));
                if !description.is_empty() { ui.label(RichText::new(description).size(SMALL).color(t.muted)); }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| { out = Some(control(ui)); });
        });
    });
    out.unwrap()
}

/// A connector or device: icon, name, one line of detail, a status badge and one action.
pub fn connector_row(ui: &mut Ui, icon_name: &str, name: &str, detail: &str, status: Status, word: &str, action: &str) -> Response {
    let t = theme(ui);
    let mut clicked = None;
    Frame::new().inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE[2];
            if let Some(img) = icon(ui.ctx(), icon_name, ICON, t.text) { ui.add(img); }
            ui.vertical(|ui| {
                ui.label(RichText::new(name).size(BODY).color(t.text));
                ui.label(RichText::new(detail).size(SMALL).color(t.muted));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                clicked = Some(button(ui, Kind::Secondary, None, action));
                badge(ui, status, word);
            });
        });
    });
    clicked.unwrap()
}

/// A search field with the search icon drawn in it.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    let t = theme(ui);
    Frame::new().fill(t.surface2).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::symmetric(SPACE[2] as i8, 6)).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(img) = icon(ui.ctx(), "research", ICON_SMALL, t.muted) { ui.add(img); }
                ui.add(egui::TextEdit::singleline(text).hint_text(hint).frame(egui::Frame::NONE).desired_width(f32::INFINITY))
            }).inner
        }).inner
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step { Stay, Back, Next, Skip }

/// One step of a setup: "Step 2 of 6", a progress bar, the task as a title, one sentence, one control (`body`), and
/// Back on the left with the primary action on the right. `action` is "Continue", or the real action on the last card.
pub struct Card<'a> { pub step: usize, pub of: usize, pub title: &'a str, pub lead: &'a str, pub action: &'a str, pub optional: bool }

pub fn wizard_card(ui: &mut Ui, c: &Card, body: impl FnOnce(&mut Ui)) -> Step {
    let t = theme(ui);
    let mut go = Step::Stay;
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::same(SPACE[4] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width().min(520.0));
            ui.label(RichText::new(format!("Step {} of {}", c.step, c.of)).size(CAPTION).color(t.muted));
            ui.add_space(SPACE[0]);
            let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
            ui.painter().rect_filled(bar, CornerRadius::same(2), t.surface2);
            let mut done = bar; done.set_width(bar.width() * c.step as f32 / c.of.max(1) as f32);
            ui.painter().rect_filled(done, CornerRadius::same(2), t.accent);
            ui.add_space(SPACE[4]);
            ui.label(strong(c.title, TITLE).color(t.text));
            ui.add_space(SPACE[1]);
            ui.label(RichText::new(c.lead).size(BODY).color(t.muted));
            ui.add_space(SPACE[3]);
            body(ui);
            ui.add_space(SPACE[4]);
            ui.horizontal(|ui| {
                if c.step > 1 && button(ui, Kind::Ghost, Some("chevronLeft"), "Back").clicked() { go = Step::Back; }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Kind::Primary, None, c.action).clicked() { go = Step::Next; }
                    if c.optional && button(ui, Kind::Ghost, None, "Skip").clicked() { go = Step::Skip; }
                });
            });
        });
    go
}
