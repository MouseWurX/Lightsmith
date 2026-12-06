//! Pictures of the Tools and Routines pages against the fake brain, for review. Ignored by default:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-tools --test shots -- --ignored
mod support;
use egui::{Context, RawInput, Rect, Vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use lightsmith_page_tools::routines::Sel;
use lightsmith_page_tools::tools::Section;
use lightsmith_page_tools::{RoutinesPage, ToolsPage};
use lightsmith_shell::{Ctx, Page};
use serde_json::json;
use support::*;

fn shot(_r: &mut EguiSoftwareRender, _ctx: &Context, page: &mut dyn Page, cx: &mut Ctx, file: &str) {
    let Ok(dir) = std::env::var("SHOTS") else { return };
    // A fresh context and renderer per picture, so the font atlas reaches this renderer.
    let ctx = &Context::default();
    lightsmith_ui::install(ctx, lightsmith_ui::tokens::Theme::dark());
    let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let (size, scale) = (Vec2::new(1280.0, 800.0), 2.0);
    let (w, h) = ((size.x * scale) as usize, (size.y * scale) as usize);
    let mut buf = vec![[0u8; 4]; w * h];
    for _ in 0..5 {
        ctx.set_pixels_per_point(scale);
        let out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), ..Default::default() }, |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx));
        });
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        r.render(&mut BufferMutRef::new(&mut buf, w, h), &prims, &out.textures_delta, out.pixels_per_point);
    }
    let mut pm = resvg::tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
    std::fs::create_dir_all(&dir).unwrap();
    pm.save_png(std::path::Path::new(&dir).join(file)).unwrap();
}

#[test]
#[ignore]
fn pictures() {
    let brain = FakeBrain::start();
    brain.on("GET", "/api/hands", golden("hands", "GET /api/hands"));
    brain.on("GET", "/api/hands/schedules", json!({ "on": true, "platform": "win32", "list": [
        { "id": "s1", "name": "Tidy Downloads", "says": "every Monday at 09:00", "enabled": true, "nextDue": 4_000_000_000_000u64, "lastResult": { "ok": true }, "job": { "task": "Tidy my Downloads folder" } } ] }));
    let mut rend = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut h = Harness::new(ToolsPage::new(), brain.clone());
    h.frame();
    h.settle();
    for s in Section::ALL {
        h.page.section = s;
        let name = format!("tools-{}.png", s.title().to_lowercase().replace(' ', "-"));
        shot(&mut rend, &h.ctx, &mut h.page, &mut h.cx, &name);
    }
    let rb = FakeBrain::start();
    rb.on("GET", "/api/routines", golden("routines", "GET /api/routines"));
    rb.on("GET", "/api/routines?id=daily", golden("routines", "GET /api/routines?id=daily"));
    rb.on("GET", "/api/routines?id=broken", golden("routines", "GET /api/routines?id=broken"));
    let mut rend2 = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut r = Harness::new(RoutinesPage::new(), rb);
    r.frame();
    r.settle();
    shot(&mut rend2, &r.ctx, &mut r.page, &mut r.cx, "routines-broken.png");
    r.with(|p, cx| p.open(cx, "daily"));
    r.frame();
    shot(&mut rend2, &r.ctx, &mut r.page, &mut r.cx, "routines-daily.png");
    r.page.sel = Some(Sel::Node("n3".into()));
    shot(&mut rend2, &r.ctx, &mut r.page, &mut r.cx, "routines-step.png");
    r.page.sel = None;
    r.page.import_open = true;
    shot(&mut rend2, &r.ctx, &mut r.page, &mut r.cx, "routines-import.png");
}
