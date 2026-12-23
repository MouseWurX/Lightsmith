// Bob's theme in quick view: the colours, font and corners his page uses, from the brain's /api/look
// (src/look-colours.js, which works them out with public/themes.js), so quick view always matches the page.
use egui::Color32;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pal {
    pub bg: Color32, pub panel: Color32, pub card: Color32, pub you: Color32, pub line: Color32,
    pub text: Color32, pub muted: Color32, pub accent: Color32, pub on_accent: Color32, pub bad: Color32,
    pub radius: f32,
}

// Until the brain answers: Moondust, Bob's default theme.
impl Default for Pal {
    fn default() -> Self {
        let h = |s: &str| hex(s).unwrap();
        Pal { bg: h("#0a0d0f"), panel: h("#14181b"), card: h("#1b2125"), you: h("#1c282c"), line: h("#2a3236"), text: h("#dce4e6"),
              muted: h("#8c969b"), accent: h("#4fa3ad"), on_accent: h("#0a0d0f"), bad: h("#d66858"), radius: 8.0 }
    }
}

pub fn hex(s: &str) -> Option<Color32> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 { return None; }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some(Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

pub fn is_light(c: Color32) -> bool { 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32 > 150.0 }

impl Pal {
    // /api/look: { colors: { bg, panel, ... }, radius, font }. Anything missing keeps the default.
    pub fn from_look(v: &Value) -> Pal {
        let d = Pal::default();
        let c = |k: &str, or: Color32| v.pointer(&format!("/colors/{}", k)).and_then(|x| x.as_str()).and_then(hex).unwrap_or(or);
        Pal {
            bg: c("bg", d.bg), panel: c("panel", d.panel), card: c("card", d.card), you: c("you", d.you), line: c("line", d.line),
            text: c("text", d.text), muted: c("muted", d.muted), accent: c("accent", d.accent), on_accent: c("onAccent", d.on_accent), bad: c("bad", d.bad),
            radius: v.get("radius").and_then(|r| r.as_f64()).map(|r| r.clamp(0.0, 24.0) as f32).unwrap_or(d.radius),
        }
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut v = if is_light(self.bg) { egui::Visuals::light() } else { egui::Visuals::dark() };
        v.panel_fill = self.bg;
        v.window_fill = self.panel;
        v.extreme_bg_color = self.panel;
        v.faint_bg_color = self.card;
        v.override_text_color = Some(self.text);
        v.selection.bg_fill = self.accent.gamma_multiply(0.5);
        v.hyperlink_color = self.accent;
        v.window_stroke = egui::Stroke::new(1.0_f32, self.line);
        let r = egui::CornerRadius::same(self.radius.round() as u8);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] { w.corner_radius = r; }
        v.widgets.inactive.weak_bg_fill = self.card;
        v.widgets.inactive.bg_fill = self.card;
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, self.line);
        ctx.set_visuals(v);
    }
}

// The theme's font (public/themes.js FONTS) from the computer's own fonts, first in line so it's used for text;
// egui's own fonts stay behind it for anything it lacks. IBM Plex Mono ships only as web fonts, which egui can't
// read, so the computer's own monospace font stands in for it. Missing files are skipped.
pub fn font_files(key: &str) -> Vec<String> {
    let w = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let win = |f: &str| format!("{}\\Fonts\\{}", w, f);
    let mac = |f: &str| format!("/System/Library/Fonts/Supplemental/{}", f);
    let lin = |f: &str| format!("/usr/share/fonts/truetype/dejavu/{}", f);
    match key {
        "plex" | "mono" => vec![win("consola.ttf"), "/System/Library/Fonts/Menlo.ttc".into(), lin("DejaVuSansMono.ttf")],
        "serif" => vec![win("georgia.ttf"), mac("Georgia.ttf"), lin("DejaVuSerif.ttf")],
        _ => vec![win("segoeui.ttf"), mac("Arial.ttf"), lin("DejaVuSans.ttf")],
    }
}

pub fn is_mono(key: &str) -> bool { key == "plex" || key == "mono" }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_page_colours_come_through_and_missing_ones_keep_the_default() {
        let p = Pal::from_look(&json!({ "colors": { "bg": "#080A0F", "accent": "#6AA9FF", "text": "oops" }, "radius": 0 }));
        assert_eq!(p.bg, Color32::from_rgb(8, 10, 15));
        assert_eq!(p.accent, Color32::from_rgb(0x6a, 0xa9, 0xff));
        assert_eq!(p.text, Pal::default().text, "a colour that isn't #rrggbb keeps the default");
        assert_eq!(p.radius, 0.0);
        assert_eq!(Pal::from_look(&json!({})), Pal::default());
    }

    #[test]
    fn light_themes_are_drawn_light() {
        assert!(is_light(hex("#EDF2ED").unwrap()) && !is_light(hex("#0B1410").unwrap()));
    }

    #[test]
    fn each_font_has_a_stand_in_on_every_system() {
        for k in ["system", "plex", "mono", "serif", "rounded"] { assert_eq!(font_files(k).len(), 3, "{}", k); }
        assert!(is_mono("plex") && !is_mono("serif"));
    }
}
