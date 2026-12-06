// The window's themes: Lightsmith's own (System, Dark, Light and the two high-contrast ones) and the custom themes
// you make, stored in the brain's `style.custom` in the shape Bob used ({ id: "my-...", name, colors: { bg, panel,
// card, line, text, muted, accent, onAccent, good, warn, bad } }), so themes made in Bob come across as they were.
use crate::tokens::{contrast, luminance, Theme};
use egui::Color32;
use serde_json::{json, Map, Value};

/// Lightsmith's own themes: (id, label). Custom themes follow them in the Theme list.
pub const BUILT_IN: [(&str, &str); 5] = [("system", "System"), ("dark", "Dark"), ("light", "Light"), ("hc-dark", "High contrast dark"), ("hc-light", "High contrast light")];

/// The colour keys of a custom theme, with the words the editor shows, in the order it shows them.
pub const COLOR_KEYS: [(&str, &str); 11] = [
    ("bg", "Background"), ("panel", "Panels"), ("card", "Raised areas"), ("line", "Borders"), ("text", "Text"), ("muted", "Secondary text"),
    ("accent", "Accent"), ("onAccent", "Text on accent"), ("good", "Success"), ("warn", "Warning"), ("bad", "Danger"),
];

impl Theme {
    pub const fn high_contrast_dark() -> Self {
        const fn rgb(h: u32) -> Color32 { Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8) }
        Theme {
            dark: true,
            background: rgb(0x000000), surface: rgb(0x0a0a0a), surface2: rgb(0x1a1a1a), border: rgb(0xbdbdbd),
            text: rgb(0xffffff), muted: rgb(0xd6d6d6), accent: rgb(0xffc94d), on_accent: rgb(0x000000),
            success: rgb(0x5ee0a0), warning: rgb(0xffc94d), danger: rgb(0xff7a73),
        }
    }
    pub const fn high_contrast_light() -> Self {
        const fn rgb(h: u32) -> Color32 { Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8) }
        Theme {
            dark: false,
            background: rgb(0xffffff), surface: rgb(0xffffff), surface2: rgb(0xf0f0f0), border: rgb(0x1a1a1a),
            text: rgb(0x000000), muted: rgb(0x2e2e2e), accent: rgb(0x6b4200), on_accent: rgb(0xffffff),
            success: rgb(0x0b5e38), warning: rgb(0x6b4200), danger: rgb(0x9e1b16),
        }
    }

    /// A custom theme's colours over Dark or Light (whichever its background is closer to). Colours it leaves out,
    /// or that are not "#rrggbb", come from that base, so a theme can name only a few.
    pub fn from_colors(colors: &Value) -> Theme {
        let c = |k: &str| colors.get(k).and_then(Value::as_str).and_then(hex);
        let dark = c("bg").map(|b| luminance(b) < 0.4).unwrap_or(true);
        let base = if dark { Theme::dark() } else { Theme::light() };
        let mut t = Theme {
            dark,
            background: c("bg").unwrap_or(base.background), surface: c("panel").unwrap_or(base.surface), surface2: c("card").unwrap_or(base.surface2),
            border: c("line").unwrap_or(base.border), text: c("text").unwrap_or(base.text), muted: c("muted").unwrap_or(base.muted),
            accent: c("accent").unwrap_or(base.accent), on_accent: base.on_accent,
            success: c("good").unwrap_or(base.success), warning: c("warn").unwrap_or(base.warning), danger: c("bad").unwrap_or(base.danger),
        };
        t.on_accent = c("onAccent").unwrap_or_else(|| { let (d, w) = (Color32::from_rgb(0x1a, 0x14, 0x08), Color32::WHITE); if contrast(d, t.accent) >= contrast(w, t.accent) { d } else { w } });
        t
    }

    /// The theme as a custom theme's colours (the starting point when you make one from it).
    pub fn to_colors(&self) -> Value {
        let h = |c: Color32| json!(format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()));
        json!({ "bg": h(self.background), "panel": h(self.surface), "card": h(self.surface2), "line": h(self.border), "text": h(self.text),
                "muted": h(self.muted), "accent": h(self.accent), "onAccent": h(self.on_accent), "good": h(self.success), "warn": h(self.warning), "bad": h(self.danger) })
    }
}

/// "#rrggbb" as a colour.
pub fn hex(s: &str) -> Option<Color32> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some(Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// Bob's theme ids, read as the nearest of Lightsmith's: his light themes as Light, his high-contrast ones as ours,
/// everything else as Dark.
fn from_bob(id: &str) -> Option<&'static str> {
    match id {
        "homestead" | "sandbar" | "longthaw" | "drydock" => Some("light"),
        "hc-dark" => Some("hc-dark"),
        "hc-light" => Some("hc-light"),
        _ => None,
    }
}

/// The theme to draw with: `id` from `style.theme`, `custom` the `style.custom` list, `system_dark` what the
/// computer prefers (for System).
pub fn resolve(id: &str, custom: &Value, system_dark: bool) -> Theme {
    if let Some(t) = custom.as_array().into_iter().flatten().find(|t| t["id"] == json!(id)) { return Theme::from_colors(&t["colors"]); }
    match from_bob(id).unwrap_or(id) {
        "system" => if system_dark { Theme::dark() } else { Theme::light() },
        "light" => Theme::light(),
        "hc-dark" => Theme::high_contrast_dark(),
        "hc-light" => Theme::high_contrast_light(),
        _ => Theme::dark(),
    }
}

/// The Theme list: Lightsmith's own, then yours.
pub fn choices(custom: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = BUILT_IN.iter().map(|(i, l)| (i.to_string(), l.to_string())).collect();
    for t in custom.as_array().into_iter().flatten() {
        if let (Some(id), Some(name)) = (t["id"].as_str(), t["name"].as_str()) { out.push((id.into(), name.into())); }
    }
    out
}

/// A new custom theme's id: "my-" and the name in lower case, made unique among `taken`.
pub fn new_id(name: &str, taken: &[String]) -> String {
    let slug: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    let base = format!("my-{}", if slug.is_empty() { "theme".into() } else { slug.chars().take(30).collect::<String>() });
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) { id = format!("{}-{}", base, n); n += 1; }
    id
}

/// Pairs that read poorly in a custom theme (WCAG 4.5:1 for text, 3:1 for the accent against the background).
pub fn contrast_problems(colors: &Value) -> Vec<String> {
    let t = Theme::from_colors(colors);
    let mut out = Vec::new();
    for (a, b, min, words) in [(t.text, t.background, 4.5, "Text on the background"), (t.text, t.surface, 4.5, "Text on panels"),
                               (t.muted, t.surface, 4.5, "Secondary text on panels"), (t.on_accent, t.accent, 4.5, "Text on the accent"),
                               (t.accent, t.background, 3.0, "The accent on the background")] {
        let c = contrast(a, b);
        if c < min { out.push(format!("{} is hard to read ({:.1}:1; {}:1 or more is recommended).", words, c, min)); }
    }
    out
}

/// A custom theme cleaned the way the brain keeps it: id, name and only the colour keys it knows.
pub fn clean(t: &Value) -> Value {
    let mut colors = Map::new();
    for (k, _) in COLOR_KEYS { if let Some(c) = t["colors"][k].as_str().filter(|c| hex(c).is_some()) { colors.insert(k.into(), json!(c.to_lowercase())); } }
    json!({ "id": t["id"], "name": t["name"], "colors": colors })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_resolve_by_id_with_bob_ids_and_custom_ones() {
        let custom = json!([{ "id": "my-ocean", "name": "Ocean", "colors": { "bg": "#e8f4f8", "accent": "#005f73" } }]);
        assert_eq!(resolve("light", &custom, true), Theme::light());
        assert_eq!(resolve("system", &custom, false), Theme::light());
        assert_eq!(resolve("system", &custom, true), Theme::dark());
        assert_eq!(resolve("sandbar", &custom, true), Theme::light(), "Bob's light themes read as Light");
        assert_eq!(resolve("moondust", &custom, false), Theme::dark());
        assert_eq!(resolve("hc-light", &custom, true), Theme::high_contrast_light());
        let o = resolve("my-ocean", &custom, true);
        assert!(!o.dark, "a light background makes a light theme");
        assert_eq!(o.background, Color32::from_rgb(0xe8, 0xf4, 0xf8));
        assert_eq!(o.text, Theme::light().text, "left-out colours come from Light");
        assert_eq!(o.on_accent, Color32::WHITE, "text on a dark accent is white");
        assert_eq!(choices(&custom).last().unwrap(), &("my-ocean".to_string(), "Ocean".to_string()));
    }

    #[test]
    fn colours_round_trip_and_new_ids_are_unique() {
        assert_eq!(Theme::from_colors(&Theme::dark().to_colors()), Theme::dark());
        assert_eq!(Theme::from_colors(&Theme::high_contrast_light().to_colors()), Theme::high_contrast_light());
        assert_eq!(hex("#E0a84e"), Some(Color32::from_rgb(0xe0, 0xa8, 0x4e)));
        assert!(hex("e0a84e").is_none() && hex("#e0a84").is_none());
        assert_eq!(new_id("Deep Sea!", &[]), "my-deep-sea");
        assert_eq!(new_id("Deep Sea", &["my-deep-sea".into()]), "my-deep-sea-2");
        assert_eq!(new_id("***", &[]), "my-theme");
    }

    #[test]
    fn the_built_in_themes_read_well_and_poor_contrast_is_named() {
        for t in [Theme::dark(), Theme::light(), Theme::high_contrast_dark(), Theme::high_contrast_light()] {
            assert!(contrast_problems(&t.to_colors()).is_empty(), "{:?}", contrast_problems(&t.to_colors()));
        }
        let p = contrast_problems(&json!({ "bg": "#777777", "text": "#888888" }));
        assert!(p[0].starts_with("Text on the background is hard to read"));
        assert_eq!(clean(&json!({ "id": "my-x", "name": "X", "colors": { "bg": "#ABCDEF", "glow": "#000000", "text": "red" }, "font": "plex" })),
                   json!({ "id": "my-x", "name": "X", "colors": { "bg": "#abcdef" } }));
    }
}
