//! Pictures of an automation plugin's page, for review. Ignored by default:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-plugins --test shots -- --ignored
use egui::{Context, RawInput, Rect, Vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use lightsmith_page_plugins::{rules, spec, views};
use lightsmith_shell::{Brain, Ctx, Page};
use lightsmith_ui::tokens::Theme;
use serde_json::json;
use std::path::PathBuf;

fn shot(page: &mut dyn Page, cx: &mut Ctx, theme: Theme, file: &str) { shot_sized(page, cx, theme, file, Vec2::new(1100.0, 860.0)) }

fn shot_sized(page: &mut dyn Page, cx: &mut Ctx, theme: Theme, file: &str, size: Vec2) {
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let ctx = &Context::default();
    lightsmith_ui::install(ctx, theme);
    let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let scale = 2.0;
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

fn view(id: &str) -> views::automations::AutomationsView {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("catalog").join(id);
    let m = rules::parse_manifest(&std::fs::read_to_string(dir.join("plugin.json")).unwrap(), id).unwrap();
    views::automations::AutomationsView::new(spec::read(&m, &dir, &m.pages[0]).unwrap())
}

/// TACCO's whole page, tall enough to show the mining and StarStrings cards, with an RS number asked.
#[test]
#[ignore]
fn tacco_picture() {
    let (mut cx, _rx) = Ctx::new(Brain::new(9), || {});
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("catalog").join("star-citizen");
    let m = rules::parse_manifest(&std::fs::read_to_string(dir.join("plugin.json")).unwrap(), "star-citizen").unwrap();
    let mut v = views::copilot::CopilotView::new(spec::read(&m, &dir, &m.pages[0]).unwrap());
    v.ask_rs("6340");
    shot_sized(&mut v, &mut cx, Theme::dark(), "tacco-mining-strings-dark.png", Vec2::new(1100.0, 3400.0));
}

#[test]
#[ignore]
fn pictures() {
    // Port 9: nothing answers, and nothing is asked (the state is set by hand).
    let (mut cx, _rx) = Ctx::new(Brain::new(9), || {});
    for id in ["email-automations", "calendar-automations", "office-automations", "file-automations", "web-automations"] {
        let mut v = view(id);
        v.state_mut().on_reply("list", Ok(json!({ "on": true, "list": [] })));
        shot(&mut v, &mut cx, Theme::dark(), &format!("{id}-dark.png"));
    }
    // Email, light: one added, one being set up, Routines off.
    let mut v = view("email-automations");
    let st = v.state_mut();
    st.on_reply("list", Ok(json!({ "on": false, "list": [ { "name": "Morning inbox brief" } ] })));
    st.open = Some(1);
    st.items[1].asks[0].value = "accounts@bank.example".into();
    st.note = Some((true, "Added \"Morning inbox brief\" to Routines, switched off. Open it in Routines, look it over and approve it to switch it on.".into()));
    shot(&mut v, &mut cx, Theme::light(), "email-automations-light.png");
    // Files, a blank filled in wrong.
    let mut v = view("file-automations");
    let st = v.state_mut();
    st.on_reply("list", Ok(json!({ "on": true, "list": [] })));
    st.open = Some(0);
    st.items[0].asks[0].value = "Downloads".into();
    shot(&mut v, &mut cx, Theme::dark(), "file-automations-setup.png");
}
