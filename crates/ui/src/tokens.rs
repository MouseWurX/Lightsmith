// Design tokens from the Lightsmith UI spec ("Visual style"): one type scale, ten colour roles, one spacing scale and
// two radii. Nothing in Lightsmith picks its own colour or size; it asks for a role from here.
use egui::Color32;

/// Type scale, in points: caption, small, body, subtitle, title, display. Desktop density: 13 pt body, like VS Code and
/// Windows' own apps at 100% scale (Inter runs a little larger than Segoe UI at the same size). The Text size setting
/// scales all of it for people who want bigger.
pub const TYPE: [f32; 6] = [11.0, 12.0, 13.0, 14.0, 17.0, 24.0];
pub const CAPTION: f32 = TYPE[0];
pub const SMALL: f32 = TYPE[1];
pub const BODY: f32 = TYPE[2];
pub const SUBTITLE: f32 = TYPE[3];
pub const TITLE: f32 = TYPE[4];
pub const DISPLAY: f32 = TYPE[5];

/// Spacing scale, in points.
pub const SPACE: [f32; 7] = [4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0];

/// Radius for controls (buttons, fields, selects) and for panels (cards, dialogs).
pub const RADIUS_CONTROL: u8 = 6;
pub const RADIUS_PANEL: u8 = 10;

/// Icon sizes, in points.
pub const ICON_SMALL: f32 = 14.0;
pub const ICON: f32 = 16.0;

/// Height of a control (button, field, select) and of a row in a list or menu.
pub const CONTROL: f32 = 28.0;

/// The ten colour roles. Themes change only these; the lamp themes change only the accent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub background: Color32,
    pub surface: Color32,
    pub surface2: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

const fn rgb(h: u32) -> Color32 { Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8) }

impl Theme {
    pub const fn dark() -> Self {
        Theme {
            dark: true,
            background: rgb(0x111316), surface: rgb(0x181b1f), surface2: rgb(0x20242a), border: rgb(0x2e333a),
            text: rgb(0xe8eaed), muted: rgb(0x9aa1ab), accent: rgb(0xe0a84e), on_accent: rgb(0x1a1408),
            success: rgb(0x4cb782), warning: rgb(0xe0a84e), danger: rgb(0xe5605b),
        }
    }
    pub const fn light() -> Self {
        Theme {
            dark: false,
            background: rgb(0xf6f6f4), surface: rgb(0xffffff), surface2: rgb(0xefefec), border: rgb(0xd9d9d4),
            text: rgb(0x1c1d1f), muted: rgb(0x62666d), accent: rgb(0x8f5e12), on_accent: rgb(0xffffff),
            success: rgb(0x23845a), warning: rgb(0x9a6512), danger: rgb(0xc23b36),
        }
    }
    /// The same theme with another accent (a lamp colour); the text on it stays readable.
    pub fn with_accent(mut self, mut accent: Color32) -> Self {
        // A mid-tone lamp (violet, grey) reads poorly with either text colour: deepen it until white text passes 4.5:1.
        while contrast(rgb(0xffffff), accent).max(contrast(rgb(0x1a1408), accent)) < 4.5 {
            accent = Color32::from_rgb((accent.r() as f32 * 0.94) as u8, (accent.g() as f32 * 0.94) as u8, (accent.b() as f32 * 0.94) as u8);
        }
        self.accent = accent;
        // Whichever of near-black and white reads better on it.
        let (d, w) = (rgb(0x1a1408), rgb(0xffffff));
        self.on_accent = if contrast(d, accent) >= contrast(w, accent) { d } else { w };
        self
    }
}

/// Relative luminance (WCAG), 0 to 1.
pub fn luminance(c: Color32) -> f32 {
    let f = |v: u8| { let s = v as f32 / 255.0; if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) } };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// WCAG contrast ratio between two colours, 1 to 21.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable_on_every_surface_in_both_themes() {
        for t in [Theme::dark(), Theme::light()] {
            for bg in [t.background, t.surface, t.surface2] {
                assert!(contrast(t.text, bg) >= 7.0, "body text needs 7:1 (AAA)");
                assert!(contrast(t.muted, bg) >= 4.5, "muted text needs 4.5:1 (AA)");
            }
            assert!(contrast(t.on_accent, t.accent) >= 4.5, "button text on the accent needs 4.5:1");
            for s in [t.success, t.warning, t.danger] { assert!(contrast(s, t.surface) >= 3.0, "status colours need 3:1 beside their word"); }
        }
    }

    #[test]
    fn any_lamp_accent_keeps_its_button_text_readable() {
        assert_eq!(Theme::dark().with_accent(rgb(0x4f8cff)).accent, rgb(0x4f8cff), "an accent that already reads well is kept as it is");
        for h in [0xe0a84e, 0x4f8cff, 0x8b5cf6, 0x10b981, 0xf43f5e, 0xffffff, 0x000000, 0x777777] {
            let t = Theme::dark().with_accent(rgb(h));
            assert!(contrast(t.on_accent, t.accent) >= 4.5, "accent {:06x}", h);
        }
    }

    #[test]
    fn scales_are_the_spec() {
        assert_eq!(TYPE, [11.0, 12.0, 13.0, 14.0, 17.0, 24.0]);
        assert_eq!(SPACE, [4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0]);
        assert_eq!((RADIUS_CONTROL, RADIUS_PANEL), (6, 10));
    }
}
