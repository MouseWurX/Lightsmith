// Lightsmith's design system (the "Visual style" and "Handoff" parts of the Lightsmith UI spec): tokens, the line
// icons and the components every Lightsmith screen is built from. No emoji: status is a dot and a word, and pictures
// are line icons.
pub mod connect_panels;
pub mod dialog;
pub mod find;
pub mod help;
pub mod icons;
pub mod tokens;
pub mod form;
pub mod mesh_status;
pub mod mesh_files;
pub mod panels;
pub mod lock_reset;
pub mod looked_up;
pub mod people;
pub mod screens;
pub mod themes;
pub mod widgets;

use egui::{Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Stroke, TextStyle};
use std::sync::Arc;
use tokens::*;

/// Inter for all interface text; egui's own monospace for code, paths and keys.
pub fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    f.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../fonts/Inter-Regular.otf"))));
    f.font_data.insert("inter-semibold".into(), Arc::new(FontData::from_static(include_bytes!("../fonts/Inter-SemiBold.otf"))));
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    f.families.insert(FontFamily::Name("strong".into()), vec!["inter-semibold".into(), "inter".into()]);
    f
}

/// Applies the fonts once and the theme each time it changes.
pub fn install(ctx: &Context, t: Theme) {
    ctx.set_fonts(fonts());
    set_theme(ctx, t);
}

pub fn set_theme(ctx: &Context, t: Theme) {
    ctx.data_mut(|d| d.insert_temp(Id::new("lightsmith-theme"), t));
    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(CAPTION)),
        (TextStyle::Body, FontId::proportional(BODY)),
        (TextStyle::Button, FontId::proportional(BODY)),
        (TextStyle::Heading, FontId::new(TITLE, FontFamily::Name("strong".into()))),
        (TextStyle::Monospace, FontId::monospace(SMALL)),
    ].into();
    style.spacing.item_spacing = egui::vec2(SPACE[1], SPACE[1]);
    style.spacing.button_padding = egui::vec2(SPACE[2] - 2.0, SPACE[0]);
    style.spacing.interact_size.y = CONTROL;
    let mut v = if t.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = t.background;
    v.window_fill = t.surface;
    v.extreme_bg_color = t.surface2;
    v.faint_bg_color = t.surface2;
    v.override_text_color = Some(t.text);
    v.hyperlink_color = t.accent;
    v.selection.bg_fill = t.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0_f32, t.accent);
    v.window_stroke = Stroke::new(1.0_f32, t.border);
    v.window_corner_radius = CornerRadius::same(RADIUS_PANEL);
    v.menu_corner_radius = CornerRadius::same(RADIUS_PANEL);
    v.error_fg_color = t.danger;
    v.warn_fg_color = t.warning;
    let r = CornerRadius::same(RADIUS_CONTROL);
    for (w, fill) in [(&mut v.widgets.noninteractive, t.surface), (&mut v.widgets.inactive, t.surface2), (&mut v.widgets.hovered, t.surface2),
                      (&mut v.widgets.active, t.surface2), (&mut v.widgets.open, t.surface2)] {
        w.corner_radius = r;
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, t.border);
        w.fg_stroke = Stroke::new(1.0_f32, t.text);
    }
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, t.muted);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, t.accent);
    style.visuals = v;
    ctx.set_global_style(style);
}

/// The theme in use (dark until one is set).
pub fn theme_of(ctx: &Context) -> Theme { ctx.data(|d| d.get_temp(Id::new("lightsmith-theme"))).unwrap_or(Theme::dark()) }
