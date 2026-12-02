//! Drawing the expert maps with the egui painter, in theme colours only. Shared by the activation monitor and
//! MoE router tracing: layers across, experts down, one cell per expert.
use egui::{Color32, Rect, Sense, Stroke, StrokeKind, Ui};
use lightsmith_ui::tokens::Theme;

/// A colour part way from `a` to `b` (0 = a, 1 = b).
pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// A heat scale between two theme roles: the surface for nothing, the accent for the most.
pub fn heat(t: &Theme, v: f32) -> Color32 { lerp(t.surface2, t.accent, v) }

/// One colour per skill, from the theme's roles and the blends between them. Skills also carry a letter, so
/// colour is never the only way to tell them apart.
pub fn skill_colour(t: &Theme, i: usize) -> Color32 {
    let mut roles: Vec<Color32> = vec![];
    for c in [t.accent, t.success, t.danger, t.warning, t.text, t.muted] { if !roles.contains(&c) { roles.push(c); } }
    for (a, b) in [(t.accent, t.success), (t.success, t.danger), (t.danger, t.accent), (t.accent, t.text), (t.success, t.text), (t.danger, t.text)] {
        let c = lerp(a, b, 0.5); if !roles.contains(&c) { roles.push(c); }
    }
    roles[i % roles.len()]
}

/// How one cell of a map is drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cell {
    pub fill: Option<Color32>,
    pub outline: Option<Color32>,
    /// A cross through the cell (turned off but wanted).
    pub cross: Option<Color32>,
}

/// Draws a map of `layers` columns and `experts` rows. Returns the (layer, expert) pressed, if any.
pub fn map(ui: &mut Ui, layers: usize, experts: usize, max_h: f32, cell: impl Fn(usize, usize) -> Cell) -> Option<(usize, usize)> {
    if layers == 0 || experts == 0 { return None; }
    let t = lightsmith_ui::widgets::theme(ui);
    let w = (ui.available_width() / layers as f32).clamp(1.0, 14.0).floor().max(1.0);
    let h = (max_h / experts as f32).clamp(1.0, 6.0).floor().max(1.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w * layers as f32, h * experts as f32), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, t.background);
        let gap = if w > 3.0 && h > 3.0 { 1.0 } else { 0.0 };
        for l in 0..layers {
            for e in 0..experts {
                let c = cell(l, e);
                let r = Rect::from_min_size(egui::pos2(rect.left() + l as f32 * w, rect.top() + e as f32 * h), egui::vec2(w - gap, h - gap));
                if let Some(f) = c.fill { p.rect_filled(r, 0.0, f); }
                if let Some(o) = c.outline { p.rect_stroke(r.shrink(0.5), 0.0, Stroke::new(1.0_f32, o), StrokeKind::Inside); }
                if let Some(x) = c.cross { p.line_segment([r.left_top(), r.right_bottom()], Stroke::new(1.0_f32, x)); }
            }
        }
    }
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let l = ((pos.x - rect.left()) / w) as usize; let e = ((pos.y - rect.top()) / h) as usize;
            if l < layers && e < experts { return Some((l, e)); }
        }
    }
    None
}

/// A horizontal bar of `v` (0..1) in `colour`, with the theme's track behind it.
pub fn bar(ui: &mut Ui, width: f32, v: f32, colour: Color32) {
    let t = lightsmith_ui::widgets::theme(ui);
    let (r, _) = ui.allocate_exact_size(egui::vec2(width, 8.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, t.surface2);
    let mut f = r; f.set_width(r.width() * v.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, 2.0, colour);
}

/// A small square swatch of a colour, beside its word.
pub fn swatch(ui: &mut Ui, colour: Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, colour);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_runs_between_the_two_colours() {
        let (a, b) = (Color32::from_rgb(0, 0, 0), Color32::from_rgb(200, 100, 50));
        assert_eq!(lerp(a, b, 0.0), a); assert_eq!(lerp(a, b, 1.0), b); assert_eq!(lerp(a, b, 0.5), Color32::from_rgb(100, 50, 25));
        assert_eq!(lerp(a, b, 7.0), b, "clamped");
    }

    #[test]
    fn skills_get_distinct_theme_colours() {
        for t in [Theme::dark(), Theme::light()] {
            let c: Vec<Color32> = (0..8).map(|i| skill_colour(&t, i)).collect();
            for i in 0..c.len() { for j in 0..i { assert_ne!(c[i], c[j], "skills {} and {}", i, j); } }
        }
    }
}
