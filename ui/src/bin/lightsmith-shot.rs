// Pictures of Lightsmith's screens with no window, drawn on the CPU like the app itself:
//   lightsmith-shot OUT_DIR [--light] [--scale 2]
// It writes components.png, settings.png, settings-general.png, setup.png, find.png and help.png, for review and for
// the look checks.
use egui::{Context, RawInput, Rect, Vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use lightsmith_ui::screens;
use lightsmith_ui::tokens::Theme;
use std::path::PathBuf;

fn shot(r: &mut EguiSoftwareRender, ctx: &Context, size: Vec2, scale: f32, mut draw: impl FnMut(&mut egui::Ui)) -> resvg::tiny_skia::Pixmap {
    let (w, h) = ((size.x * scale) as usize, (size.y * scale) as usize);
    let mut buf = vec![[0u8; 4]; w * h];
    // A few frames: the first one lays out and loads fonts and icons, the later ones draw with them settled.
    for _ in 0..4 {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), ..Default::default() };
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
    // Find anything over an empty window, with a query typed, and Help at the Effort topic.
    let topics = lightsmith_ui::help::all_topics(&screens::catalog());
    let mut items: Vec<lightsmith_ui::find::Item> = [("chat", "Chat"), ("lab", "Lab"), ("help", "Help"), ("plugins", "Plugins"), ("settings", "Settings")]
        .iter().map(|(id, t)| lightsmith_ui::find::Item::page(id, t, "")).collect();
    for s in screens::catalog()["settings"].as_array().unwrap() {
        items.push(lightsmith_ui::find::Item { label: s["label"].as_str().unwrap_or("").into(), kind: "Setting".into(), words: format!("{} {}", s["description"].as_str().unwrap_or(""), s["was"].as_str().unwrap_or("")), page: "settings".into(), key: String::new() });
    }
    for t in &topics { items.push(lightsmith_ui::find::Item { label: t.title.clone(), kind: "Help".into(), words: t.words.clone(), page: "help".into(), key: t.id.clone() }); }
    let mut find = lightsmith_ui::find::Find::default();
    find.open(items);
    find.query = "read".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| { find.is_open = true; let _ = find.show(c.ctx()); }).save_png(out.join("find.png")).unwrap();
    let mut help = lightsmith_ui::help::Help::new(topics);
    help.open("effort");
    let bg = t.background;
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(bg).inner_margin(egui::Margin::same(24))).show_inside(c, |ui| help.show(ui));
    }).save_png(out.join("help.png")).unwrap();
    println!("Wrote components.png, settings.png, settings-general.png, setup.png, find.png and help.png to {}", out.display());
}
