// The before and after maps as pictures for a model card (lab_maps.rs has the numbers): PNG, 2400 pixels wide, light or
// dark. Layers run across and experts down; every panel shares one colour scale, printed under them. A grey cell is an
// expert the cut took out, a gap is a layer without experts. The other weights are three rows under each change map.

use crate::lab_maps::{numbers, percent, OTHERS};
use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
use serde_json::Value;

type Rgb = [u8; 3];

/// One hue from nothing to most (light to dark on a light card, dark to light on a dark one).
const RAMP: [Rgb; 13] = [
    [0xcc, 0xe3, 0xfd], [0xb6, 0xd5, 0xf8], [0x9d, 0xc8, 0xf7], [0x84, 0xb9, 0xf3], [0x6a, 0xab, 0xf1], [0x51, 0x9c, 0xed], [0x33, 0x8c, 0xed], [0x25, 0x7d, 0xe0], [0x23, 0x70, 0xcd], [0x1b, 0x64, 0xbe], [0x17, 0x57, 0xac],
    [0x0f, 0x4a, 0x96], [0x0e, 0x3d, 0x7e],
];

struct Look {
    back: Rgb,
    text: Rgb,
    quiet: Rgb,
    gone: Rgb,
    dark: bool,
}

impl Look {
    fn of(dark: bool) -> Look {
        if dark {
            Look { back: [0x19; 3], text: [0xef; 3], quiet: [0x9c; 3], gone: [0x3c; 3], dark }
        } else {
            Look { back: [0xff; 3], text: [0x19; 3], quiet: [0x66; 3], gone: [0xd6; 3], dark }
        }
    }
    fn heat(&self, v: f64) -> Rgb {
        let x = v.clamp(0.0, 1.0) * (RAMP.len() - 1) as f64;
        let x = if self.dark { (RAMP.len() - 1) as f64 - x } else { x };
        let (i, f) = ((x as usize).min(RAMP.len() - 2), x - (x as usize).min(RAMP.len() - 2) as f64);
        std::array::from_fn(|c| (RAMP[i][c] as f64 + (RAMP[i + 1][c] as f64 - RAMP[i][c] as f64) * f).round() as u8)
    }
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize, c: Rgb) -> Canvas {
        Canvas { w, h, px: c.repeat(w * h) }
    }
    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, c: Rgb) {
        for r in y..(y + h).min(self.h) {
            for q in x..(x + w).min(self.w) {
                self.px[3 * (r * self.w + q)..][..3].copy_from_slice(&c);
            }
        }
    }
    /// Text with its top left at x, y (or its right end at x); its width.
    fn text(&mut self, f: &FontRef, size: f32, x: f32, y: f32, right: bool, c: Rgb, t: &str) -> f32 {
        let s = f.as_scaled(PxScale::from(size));
        let width = width(f, size, t);
        let (mut at, mut last) = (if right { x - width } else { x }, None);
        for ch in t.chars() {
            let id = s.glyph_id(ch);
            if let Some(l) = last {
                at += s.kern(l, id);
            }
            let g = id.with_scale_and_position(PxScale::from(size), point(at, y + s.ascent()));
            if let Some(o) = f.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, a| {
                    let (px, py) = (b.min.x as i64 + gx as i64, b.min.y as i64 + gy as i64);
                    if px >= 0 && py >= 0 && (px as usize) < self.w && (py as usize) < self.h {
                        let i = 3 * (py as usize * self.w + px as usize);
                        for k in 0..3 {
                            self.px[i + k] = (self.px[i + k] as f32 + (c[k] as f32 - self.px[i + k] as f32) * a.min(1.0)).round() as u8;
                        }
                    }
                });
            }
            at += s.h_advance(id);
            last = Some(id);
        }
        width
    }
    fn png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity(self.h * (3 * self.w + 1));
        for r in self.px.chunks(3 * self.w) {
            raw.push(0);
            raw.extend_from_slice(r);
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut head = vec![];
        head.extend((self.w as u32).to_be_bytes());
        head.extend((self.h as u32).to_be_bytes());
        head.extend([8, 2, 0, 0, 0]);
        // 144 dots an inch: the picture is drawn at twice its size on a page.
        let dots = [5669u32.to_be_bytes(), 5669u32.to_be_bytes()].concat();
        for (kind, data) in [(b"IHDR", head), (b"pHYs", [dots, vec![1]].concat()), (b"IDAT", miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6)), (b"IEND", vec![])] {
            out.extend((data.len() as u32).to_be_bytes());
            let body = [&kind[..], &data].concat();
            out.extend(&body);
            out.extend(crate::zip::crc32(&body).to_be_bytes());
        }
        out
    }
}

fn width(f: &FontRef, size: f32, t: &str) -> f32 {
    let s = f.as_scaled(PxScale::from(size));
    t.chars().map(|c| s.h_advance(s.glyph_id(c))).sum()
}

/// Text cut to fit, with dots.
fn fit(f: &FontRef, size: f32, t: &str, max: f32) -> String {
    if width(f, size, t) <= max {
        return t.to_string();
    }
    let mut c: Vec<char> = t.chars().collect();
    while !c.is_empty() && width(f, size, &(c.iter().collect::<String>() + "...")) > max {
        c.pop();
    }
    c.iter().collect::<String>() + "..."
}

/// The colour scale's ends: from nothing for a change, else from the 2nd to the 98th of a hundred over every panel.
pub fn scale(m: &Value, what: &str) -> (f64, f64) {
    let mut v = numbers(&m[what]);
    if what == "change" {
        v.extend(numbers(&m["others"]));
    }
    v.sort_by(f64::total_cmp);
    let at = |p: f64| v.get(((v.len() as f64 * p) as usize).min(v.len().saturating_sub(1))).copied().unwrap_or(0.0);
    let (lo, hi) = if what == "change" { (0.0, at(0.98)) } else { (at(0.02), at(0.98)) };
    // A change nobody could see in the numbers either shouldn't fill the scale.
    (lo, if hi > lo { hi } else { lo + 0.01 })
}

/// One picture: `what` is "change" or "strength".
pub fn picture(m: &Value, what: &str, dark: bool) -> Vec<u8> {
    let look = Look::of(dark);
    let plain = FontRef::try_from_slice(include_bytes!("../../ui/fonts/Inter-Regular.otf")).expect("the app's font");
    let strong = FontRef::try_from_slice(include_bytes!("../../ui/fonts/Inter-SemiBold.otf")).expect("the app's font");
    let change = what == "change";
    let panels: Vec<(&str, &str)> = if change {
        vec![("cut", "After the cut, from the original"), ("healed", "After the heal, from the original"), ("heal", "What the heal alone changed")]
    } else {
        vec![("original", "Original"), ("cut", "After the cut"), ("healed", "After the heal")]
    }
    .into_iter()
    .filter(|p| m[what][p.0].is_array())
    .collect();
    let (layers, experts) = (m["layers"].as_u64().unwrap_or(1).max(1) as usize, m["experts"].as_u64().unwrap_or(1).max(1) as usize);
    const W: usize = 2400;
    const LEFT: usize = 150;
    const GAP: usize = 60;
    let room = (W - LEFT - 80 - GAP * (panels.len() - 1)) / panels.len();
    let cw = (room / layers).clamp(1, 48);
    let ch = (1024 / experts).clamp(1, 40);
    let ph = ch * experts;
    let strip = if change { 3 * 44 + 20 } else { 0 };
    let top = 250;
    let h = top + ph + 60 + strip + 200;
    let mut c = Canvas::new(W, h, look.back);
    let title = format!("{}: {}", m["name"].as_str().unwrap_or(""), if change { "how far each expert's weights moved" } else { "how strong each expert's weights are" });
    c.text(&strong, 44.0, LEFT as f32, 44.0, false, look.text, &fit(&strong, 44.0, &title, (W - LEFT - 80) as f32));
    let under = if change { "Difference as a share of the original's own size, from the same sample of rows in every file." } else { "Against the average expert on the same layer of the original." };
    c.text(&plain, 28.0, LEFT as f32, 104.0, false, look.quiet, under);
    let (lo, hi) = scale(m, what);
    let gap_x = usize::from(cw >= 6) * 2;
    let gap_y = usize::from(ch >= 6) * 2;
    for (i, (key, label)) in panels.iter().enumerate() {
        let x0 = LEFT + i * (room + GAP);
        let l = fit(&strong, 30.0, label, room as f32);
        c.text(&strong, 30.0, x0 as f32, (top - 72) as f32, false, look.text, &l);
        for l in 0..layers {
            for e in 0..experts {
                let v = &m[what][*key][l][e];
                let colour = match v.as_f64() {
                    Some(v) => look.heat((v - lo) / (hi - lo)),
                    // In the original and not here: cut out. Not in the original either: nothing to draw.
                    None if m["expertsBefore"][l].as_u64().is_some_and(|n| (e as u64) < n) => look.gone,
                    None => continue,
                };
                c.rect(x0 + l * cw, top + e * ch, cw - gap_x, ch - gap_y, colour);
            }
        }
        // Layer numbers under, expert numbers beside the first.
        let step = [1, 2, 5, 10, 20, 50, 100].into_iter().find(|s| s * cw >= 70).unwrap_or(200);
        for l in (0..layers).step_by(step) {
            c.text(&plain, 24.0, (x0 + l * cw) as f32, (top + ph + 10) as f32, false, look.quiet, &l.to_string());
        }
        if i == 0 {
            let step = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512].into_iter().find(|s| s * ch >= 60).unwrap_or(1024);
            for e in (0..experts).step_by(step) {
                c.text(&plain, 24.0, (x0 - 14) as f32, (top + e * ch) as f32 - 6.0, true, look.quiet, &e.to_string());
            }
        }
        let axis = "Layer across, expert down";
        c.text(&plain, 24.0, x0 as f32, (top - 34) as f32, false, look.quiet, axis);
        if change {
            for (k, word) in OTHERS.iter().enumerate() {
                let y = top + ph + 60 + k * 44;
                for l in 0..layers {
                    if let Some(v) = m["others"][*key][k][l].as_f64() {
                        c.rect(x0 + l * cw, y, cw - gap_x, 16, look.heat((v - lo) / (hi - lo)));
                    }
                }
                c.text(&plain, 20.0, x0 as f32, (y + 17) as f32, false, look.quiet, word);
            }
        }
    }
    // The scale, one for every panel.
    let y = h - 130;
    let bar = 520;
    for x in 0..bar {
        c.rect(LEFT + x, y, 1, 26, look.heat(x as f64 / (bar - 1) as f64));
    }
    let (a, z) = if change { ("0%".to_string(), format!("{} or more", percent(hi))) } else { (format!("{lo:.2} times the average"), format!("{hi:.2} times")) };
    c.text(&plain, 24.0, LEFT as f32, (y + 34) as f32, false, look.text, &a);
    c.text(&plain, 24.0, (LEFT + bar) as f32, (y + 34) as f32, true, look.text, &z);
    let mut x = (LEFT + bar + 60) as f32;
    if panels.iter().any(|p| m["kept"].as_object().is_some_and(|k| k.values().any(|v| v != &m["expertsBefore"])) && p.0 != "original") {
        c.rect(x as usize, y, 26, 26, look.gone);
        x += 38.0;
        x += c.text(&plain, 24.0, x, (y - 2) as f32, false, look.text, "Taken out by the cut") + 40.0;
    }
    let round = numbers(&m["rounding"]).into_iter().fold(0.0, f64::max);
    if change && round > 0.0 {
        let t = format!("Packed files: rounding alone is up to about {} (estimate).", percent(round));
        c.text(&plain, 24.0, x, (y - 2) as f32, false, look.text, &fit(&plain, 24.0, &t, W as f32 - x - 40.0));
    }
    c.png()
}
