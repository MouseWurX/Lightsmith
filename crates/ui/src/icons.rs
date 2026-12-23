// The line icons (line-icons.js, the same file the design work produced): 24-unit drawings, stroke 1.8, round ends.
// Each is drawn once per size from its SVG source (resvg, on the CPU) in white, kept as a texture, and tinted with
// the colour it is shown in. Icons are decorative: the words beside them carry the meaning.
use egui::{Color32, ColorImage, Context, Image, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const SOURCE: &str = include_str!("../line-icons.js");

/// Every icon name and its SVG body, read from line-icons.js (`name: '<svg parts>',`).
pub fn all() -> &'static Vec<(&'static str, &'static str)> {
    static ALL: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    ALL.get_or_init(|| {
        SOURCE.lines().filter_map(|l| {
            let l = l.trim();
            let (name, rest) = l.split_once(": '")?;
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') { return None; }
            let body = rest.strip_suffix("',").or_else(|| rest.strip_suffix('\''))?;
            Some((name, body))
        }).collect()
    })
}

pub fn body(name: &str) -> Option<&'static str> { all().iter().find(|(n, _)| *n == name).map(|(_, b)| *b) }

pub fn svg(name: &str) -> Option<String> {
    Some(format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"#fff\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{}</svg>", body(name)?))
}

/// The icon drawn white on clear, `px` pixels square.
pub fn raster(name: &str, px: u32) -> Option<ColorImage> {
    let tree = resvg::usvg::Tree::from_str(&svg(name)?, &resvg::usvg::Options::default()).ok()?;
    let mut pm = resvg::tiny_skia::Pixmap::new(px, px)?;
    let s = px as f32 / 24.0;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(s, s), &mut pm.as_mut());
    // tiny-skia keeps colours premultiplied, as egui wants them.
    let px_data: Vec<Color32> = pm.pixels().iter().map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha())).collect();
    Some(ColorImage { size: [px as usize, px as usize], pixels: px_data, source_size: Vec2::splat(px as f32) })
}

type Cache = Mutex<HashMap<(String, u32), TextureHandle>>;
fn cache() -> &'static Cache { static C: OnceLock<Cache> = OnceLock::new(); C.get_or_init(Default::default) }

/// An icon `size` points square in `tint`. An unknown name shows nothing (and fails the icon test).
pub fn icon(ctx: &Context, name: &str, size: f32, tint: Color32) -> Option<Image<'static>> {
    let px = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let mut c = cache().lock().unwrap();
    let key = (name.to_string(), px);
    if !c.contains_key(&key) {
        let img = raster(name, px)?;
        c.insert(key.clone(), ctx.load_texture(format!("icon-{}-{}", name, px), img, TextureOptions::LINEAR));
    }
    Some(Image::new((c[&key].id(), Vec2::splat(size))).tint(tint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_reads_and_draws() {
        let a = all();
        assert!(a.len() >= 45, "line-icons.js has {} icons", a.len());
        for (n, _) in a.iter() {
            let img = raster(n, 40).unwrap_or_else(|| panic!("{} did not draw", n));
            let ink = img.pixels.iter().filter(|p| p.a() > 0).count();
            assert!(ink > 20, "{} drew almost nothing ({} pixels)", n, ink);
            assert!(ink < 40 * 40 / 2, "{} is mostly filled; line icons are strokes", n);
        }
    }

    #[test]
    fn the_names_the_app_uses_exist() {
        for n in ["settings", "download", "help", "mic", "speaker", "bell", "cube", "lock", "unlock", "globe", "server", "agents", "user",
                  "folder", "chart", "prev", "next", "palette", "users", "close", "warning", "code", "research", "flask", "talk", "chevronLeft", "chevronRight", "chevronDown", "check"] {
            assert!(body(n).is_some(), "missing icon {}", n);
        }
    }
}
