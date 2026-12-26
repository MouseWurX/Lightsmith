//! Pictures of the Lab against the fake brain, for review, in a 1280 by 800 window beside the app's rail (the strip
//! of the tucked-away main menu is left blank here; pictures of the real window come from running the app).
//! Ignored by default:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test shots -- --ignored
mod support;
use egui::{Context, RawInput, Rect, Vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use lightsmith_shell::Page;
use support::*;

fn shot(h: &mut Harness, width: f32, file: &str) { shot_of(h, Vec2::new(width, 800.0), file) }

fn shot_of(h: &mut Harness, size: Vec2, file: &str) {
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let ctx = &Context::default();
    lightsmith_ui::install(ctx, lightsmith_ui::tokens::Theme::dark());
    let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let scale = if size.y > 800.0 { 2.0 } else { 1.0 };
    let (w, hgt) = ((size.x * scale) as usize, (size.y * scale) as usize);
    let mut buf = vec![[0u8; 4]; w * hgt];
    for _ in 0..5 {
        ctx.set_pixels_per_point(scale);
        let out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), ..Default::default() }, |ui| {
            // The app's rail while the Lab is in front (crates/app/src/main.rs: tucked main menu, then the Lab's tool list)
            // and its page margin, so the page gets the width it gets in the app.
            egui::Panel::left("rail").resizable(false).exact_size(308.0).show_inside(ui, |ui| { ui.add_space(0.0); ui.horizontal_top(|ui| { ui.add_space(84.0); ui.vertical(|ui| h.page.side_menu(ui, &mut h.cx)); }); });
            egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin::same(24))).show_inside(ui, |ui| h.page.show(ui, &mut h.cx));
        });
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        r.render(&mut BufferMutRef::new(&mut buf, w, hgt), &prims, &out.textures_delta, out.pixels_per_point);
    }
    let mut pm = resvg::tiny_skia::Pixmap::new(w as u32, hgt as u32).unwrap();
    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
    std::fs::create_dir_all(&dir).unwrap();
    pm.save_png(std::path::Path::new(&dir).join(file)).unwrap();
}

#[test]
#[ignore]
fn pictures() {
    let mut h = Harness::new();
    h.open("build");
    for w in [1280.0, 1024.0] { shot(&mut h, w, &format!("model-builder-{}.png", w as u32)); }
}

#[test]
#[ignore]
fn self_improvement() {
    for (on, file) in [(false, "self-improvement.png"), (true, "self-improvement-running.png")] {
        let mut h = Harness::new();
        h.brain.on("GET", "/api/improve", improve_view(on));
        h.open("improve");
        shot_of(&mut h, Vec2::new(1280.0, 1700.0), file);
    }
}
