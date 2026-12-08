//! Release staging against the fake brain: what it loads, the exact body Stage sends, and drawing a finished
//! release with its versions and cards. A picture for review:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test stage -- --ignored
mod support;
use lightsmith_page_lab::tools::stage::Stage;
use serde_json::{json, Value};
use support::*;

const CARD: &str = "# Coder 4B GGUF: Q4_K_M\n\nThis folder holds the Q4_K_M version of Coder 4B, 4 B parameters, architecture qwen3.\n\n## Pedigree\n\n- Made by: Unknown\n- Quantized by: Someone\n- Converted from: FineTuner/Coder-4B\n";

fn releases() -> Value {
    json!({ "releases": [
        { "release": "Coder 4B GGUF", "folder": "Coder-4B-GGUF", "state": "done", "where": "/lab/stage/Coder-4B-GGUF", "repo": "Someone/Coder-4B-GGUF", "at": "2026-12-08T13:00:00Z",
          "versions": [
            { "folder": "Q4_K_M", "bytes": 2500000000u64, "files": [ { "file": "coder-4b-Q4_K_M.gguf", "bytes": 2500000000u64, "holds": "The whole model", "runs": "Graphics card as far as it fits." } ] },
            { "folder": "Q8_0", "bytes": 4300000000u64, "files": [
                { "file": "coder-4b-Q8_0-00001-of-00003.gguf", "bytes": 800000000u64, "holds": "Word table (token embeddings)", "runs": "System memory." },
                { "file": "coder-4b-Q8_0-00002-of-00003.gguf", "bytes": 2700000000u64, "holds": "Layers 0 to 35", "runs": "Graphics card as far as it fits." },
                { "file": "coder-4b-Q8_0-00003-of-00003.gguf", "bytes": 800000000u64, "holds": "Output layer, final norm and other small pieces", "runs": "Graphics card when every layer fits there." } ] } ],
          "readme": "---\nlicense: apache-2.0\nbase_model:\n- FineTuner/Coder-4B\nbase_model_relation: quantized\ntags:\n- gguf\n---\n\n# Coder 4B GGUF\n",
          "cards": { "Q4_K_M": CARD, "Q8_0": CARD } },
        { "release": "Old try", "folder": "Old-try", "state": "failed", "message": "Not enough room: staging writes 9.0 GB and the drive has 2.0 GB free.", "at": "2026-12-08T12:00:00Z" } ] })
}

#[test]
fn stage_sends_its_form_and_draws_releases() {
    let mut h = ToolHarness::new(Stage::default());
    h.brain.on("GET", "/api/lab/stage", releases());
    h.brain.on("POST", "/api/lab/stage", json!({ "started": true, "folder": "Coder-4B-GGUF" }));
    h.load();
    assert_eq!(h.tool.releases.len(), 2);
    h.frame();
    h.tool.picked = vec!["qwen-35b".into()];
    h.tool.name = " Coder 4B GGUF ".into();
    h.tool.repo = "Someone/Coder-4B-GGUF".into();
    h.tool.settings = "temperature 0.6".into();
    h.with(|t, n| t.start(n));
    let sent = h.brain.calls("POST", "/api/lab/stage").last().unwrap().body.clone();
    assert_eq!(sent, json!({ "brains": ["qwen-35b"], "name": "Coder 4B GGUF", "repo": "Someone/Coder-4B-GGUF", "by": "", "settings": "temperature 0.6" }));
    assert_eq!(h.brain.calls("GET", "/api/lab/stage").len(), 2, "the list is read again after starting");
    h.event(json!({ "type": "lab-stage", "state": "done" }));
    assert_eq!(h.brain.calls("GET", "/api/lab/stage").len(), 3);
    h.frame();

    let mut h = ToolHarness::new(Stage::default());
    h.brain.fail("GET", "/api/lab/stage", 404, "Not found.");
    h.load();
    assert!(!h.tool.msg.is_empty());
    h.frame();
}

#[test]
#[ignore]
fn picture() {
    use egui::{Context, RawInput, Rect, Vec2};
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    use lightsmith_page_lab::kit::Tool;
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let mut h = ToolHarness::new(Stage::default());
    h.brain.on("GET", "/api/lab/stage", releases());
    h.load();
    h.tool.picked = vec!["qwen-35b".into()];
    h.tool.name = "Coder 4B GGUF".into();
    let ctx = &Context::default();
    lightsmith_ui::install(ctx, lightsmith_ui::tokens::Theme::dark());
    let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let (size, scale) = (Vec2::new(1280.0, 1100.0), 2.0);
    let (w, hh) = ((size.x * scale) as usize, (size.y * scale) as usize);
    let mut buf = vec![[0u8; 4]; w * hh];
    for _ in 0..5 {
        ctx.set_pixels_per_point(scale);
        let (tool, cx, pending, lab) = (&mut h.tool, &mut h.cx, &mut h.pending, &h.lab);
        let id = tool.id();
        let out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), ..Default::default() }, |ui| {
            let mut net = lightsmith_page_lab::kit::Net::new(cx, id, pending);
            egui::CentralPanel::default().show_inside(ui, |ui| { egui::ScrollArea::vertical().show(ui, |ui| tool.show(ui, &mut net, lab)); });
        });
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        r.render(&mut BufferMutRef::new(&mut buf, w, hh), &prims, &out.textures_delta, out.pixels_per_point);
    }
    let mut pm = resvg::tiny_skia::Pixmap::new(w as u32, hh as u32).unwrap();
    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
    std::fs::create_dir_all(&dir).unwrap();
    pm.save_png(std::path::Path::new(&dir).join("release-staging.png")).unwrap();
}
