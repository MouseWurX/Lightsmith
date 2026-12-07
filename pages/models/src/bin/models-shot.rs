// Pictures of the Models page with no window, filled from the brain's recorded answers:
//   cargo run --release -p lightsmith-page-models --features shot --bin models-shot -- OUT_DIR [--light] [--scale 2]
// It writes models-here.png, models-catalog.png and models-roles.png, for review.
use egui::{Context, RawInput, Rect, Vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use lightsmith_page_models::{ModelsPage, Tab};
use lightsmith_shell::{Brain, Ctx, Page};
use lightsmith_ui::tokens::Theme;
use serde_json::{json, Value};
use std::path::PathBuf;

fn shot(r: &mut EguiSoftwareRender, ctx: &Context, size: Vec2, scale: f32, mut draw: impl FnMut(&mut egui::Ui)) -> resvg::tiny_skia::Pixmap {
    let (w, h) = ((size.x * scale) as usize, (size.y * scale) as usize);
    let mut buf = vec![[0u8; 4]; w * h];
    for _ in 0..4 {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), ..Default::default() };
        ctx.set_pixels_per_point(scale);
        let out = ctx.run_ui(input, |ui| {
            let t = lightsmith_ui::theme_of(ui.ctx());
            egui::Frame::new().fill(t.background).inner_margin(egui::Margin::same(24)).show(ui, |ui| { ui.set_min_size(ui.available_size()); draw(ui) });
        });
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
    let golden: Value = serde_json::from_str(include_str!("../../../../brain/tests/golden/brains.json")).unwrap();
    let body = |k: &str| golden[k]["body"].clone();
    let mut models = body("GET /api/models");
    // One running download, so the picture shows progress.
    if let Some(d) = models["downloads"].as_array_mut().and_then(|l| l.iter_mut().find(|d| d["id"] == "z-image-turbo")) {
        *d = json!({ "id": "z-image-turbo", "name": "Z-Image Turbo", "kind": "model", "state": "downloading", "done": 8.2e9, "total": 2.069e10, "rate": 4.1e7, "eta": 305 });
    }
    let hw = json!({ "spec": "Ryzen 7 · GeForce RTX 5070 Ti 16 GB · 32 GB RAM", "vramGB": 16, "ramGB": 32 });
    let ctx = Context::default();
    lightsmith_ui::install(&ctx, if light { Theme::light() } else { Theme::dark() });
    std::fs::create_dir_all(&out).unwrap();
    let (mut cx, _rx) = Ctx::new(Brain::new(1), || {});
    let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    for (tab, name) in [(Tab::Here, "models-here.png"), (Tab::Catalog, "models-catalog.png"), (Tab::Roles, "models-roles.png")] {
        let mut p = ModelsPage::with_answers(models.clone(), body("GET /api/roles"), body("GET /api/settings"), hw.clone());
        p.tab = tab;
        shot(&mut r, &ctx, Vec2::new(980.0, 900.0), scale, |ui| p.show(ui, &mut cx)).save_png(out.join(name)).unwrap();
    }
    println!("Wrote models-here.png, models-catalog.png and models-roles.png to {}", out.display());
}
