// Pictures of Lightsmith's screens with no window, drawn on the CPU like the app itself:
//   lightsmith-shot OUT_DIR [--light] [--scale 2]
// It writes components.png, settings.png, settings-general.png, setup.png and form-*.png (the settings forms in
// pages/settings/forms.json, with sample values), for review and for the look checks.
use egui::{Context, RawInput, Rect, Vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use lightsmith_ui::{form, screens};
use serde_json::json;
use lightsmith_ui::tokens::Theme;
use std::path::PathBuf;

fn shot(r: &mut EguiSoftwareRender, ctx: &Context, size: Vec2, scale: f32, mut draw: impl FnMut(&mut egui::Ui)) -> resvg::tiny_skia::Pixmap {
    let (w, h) = ((size.x * scale) as usize, (size.y * scale) as usize);
    let mut buf = vec![[0u8; 4]; w * h];
    // A few frames: the first one lays out and loads fonts and icons, the later ones draw with them settled.
    // Each frame is a second apart, so fades (a dialog opening) have finished.
    for i in 0..4 {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), time: Some(i as f64), ..Default::default() };
        ctx.set_pixels_per_point(scale);
        let out = ctx.run_ui(input, |ui| draw(ui));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        r.render(&mut BufferMutRef::new(&mut buf, w, h), &prims, &out.textures_delta, out.pixels_per_point);
    }
    let mut pm = resvg::tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
    pm
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let rest: Vec<String> = args.collect();
    let light = rest.iter().any(|a| a == "--light");
    let scale = rest.iter().position(|a| a == "--scale").and_then(|i| rest.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let t = if light { Theme::light() } else { Theme::dark() };
    let ctx = Context::default();
    lightsmith_ui::install(&ctx, t);
    std::fs::create_dir_all(&out).unwrap();
    // One renderer for every picture: egui sends the font atlas and icons to it once.
    let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut comp = screens::Gallery::default();
    shot(&mut r, &ctx, Vec2::new(760.0, 720.0), scale, |c| comp.show(c)).save_png(out.join("components.png")).unwrap();
    let mut set = screens::Settings::new(screens::catalog());
    set.section = "performance".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| set.show(c)).save_png(out.join("settings.png")).unwrap();
    set.section = "general".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| set.show(c)).save_png(out.join("settings-general.png")).unwrap();
    let mut setup = screens::Setup::default();
    setup.card = 4;
    setup.hw = screens::Hardware { gpu: "Example GPU".into(), vram_gb: 16.0, ram_gb: 32.0 };
    shot(&mut r, &ctx, Vec2::new(760.0, 560.0), scale, |c| { setup.show(c); }).save_png(out.join("setup.png")).unwrap();
    // The settings forms, over the section they open from, with sample values.
    let forms: serde_json::Value = serde_json::from_str(include_str!("../../../pages/settings/forms.json")).unwrap();
    let samples = [
        ("personality", "personalization", json!({ "wit": 3, "puns": 1, "length": 1 }), json!({})),
        ("presetList", "personalization", json!([{ "name": "Writing coach", "instructions": "Keep answers short and suggest one fix per weak sentence.", "brain": "", "effort": "medium", "temperature": 0.7, "tools": "none" }]), json!({ "brains": ["qwen3-14b"], "groups": [] })),
        ("housekeeping", "data", json!({ "enabled": true, "wakeBrain": false, "chats": { "n": 3, "unit": "months", "mode": "ask" }, "pictures": { "n": 6, "unit": "months", "mode": "ask" }, "extraFolders": [] }), json!({})),
        ("share.borrow.bobs", "devices", json!(null), json!({})),
        ("share.borrow.pick", "devices", json!({ "rules": ["leastBusy", "fastest"], "homeOnly": true, "computersOnly": false, "maxQueue": 2 }), json!({})),
    ];
    for (key, section, value, source) in samples {
        let mut f = form::Form::new(key, forms["forms"][key].clone(), Some(value), "/api/x");
        f.sources.insert("/api/x".into(), source);
        if key == "share.borrow.bobs" { f.items = vec![json!({ "name": "Office PC", "address": "100.64.0.2:7777" })]; }
        set.section = section.into();
        shot(&mut r, &ctx, Vec2::new(960.0, 720.0), scale, |c| { set.show(c); f.show(c.ctx()); }).save_png(out.join(format!("form-{}.png", key))).unwrap();
    }
    println!("Wrote components.png, settings.png, settings-general.png, setup.png and the form pictures to {}", out.display());
}
