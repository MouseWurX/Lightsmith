//! Train the whole model first (every expert included) and the Forge's list of trainable model families, against
//! the fake brain. The picture is ignored by default:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test train -- --ignored
mod support;
use lightsmith_page_lab::kit::Tool;
use lightsmith_page_lab::tools::forge::Forge;
use serde_json::{json, Value};
use support::*;

fn families(found: bool) -> Value {
    json!({
        "supportFound": found,
        "ways": [ { "id": "lora", "name": "Light (LoRA)" }, { "id": "full", "name": "Every weight, every expert" }, { "id": "frozen", "name": "Experts left alone" } ],
        "families": [
            { "id": "qwen3.5", "name": "Qwen 3.5 and 3.6", "moe": true, "ways": { "lora": if found { "ready" } else { "not yet" }, "full": "not yet", "frozen": "not yet" }, "note": if found { "One card only today." } else { "" } },
            { "id": "gpt-oss", "name": "gpt-oss", "moe": true, "ways": { "lora": "not yet", "full": "not yet", "frozen": "not yet" }, "note": "" },
            { "id": "llama", "name": "Llama", "moe": false, "ways": { "lora": "not yet", "full": "not yet", "frozen": "not yet" }, "note": "" }
        ],
        "full": { "bytesPerParam": 6, "headroom": 1.2, "maxCards": 8, "multiCard": false }
    })
}

fn harness(found: bool) -> ToolHarness<Forge> {
    let mut h = ToolHarness::new(Forge::default());
    h.brain.on("GET", "/api/lab/forge", json!({ "found": true, "looked": [], "allowed": false, "hasKey": true, "live": null, "saved": [], "plans": [ { "id": "bobert", "rungs": [] } ],
        "methods": [], "leftOut": [], "runs": [], "brains": [], "keepFiles": [], "skills": [], "lessonSets": [] }));
    h.brain.on("GET", "/api/lab/protocol", json!({ "pairs": [] }));
    h.brain.on("GET", "/api/lab/train-families", families(found));
    h.brain.on("POST", "/api/lab/forge/plan", json!({
        "problems": [], "hours": 15, "text": "{}",
        "notes": ["Training every weight of Qwen/Qwen3.6-35B-A3B (35B, every expert included) needs about 252 GB of card memory: 2 x 141 GB card at about $10 an hour. Unproven in our lab, as we have yet to test."],
        "train": { "family": "qwen3.5", "familyName": "Qwen 3.5 and 3.6", "way": "full", "wayName": "Every weight, every expert", "ready": false, "memory_gb": 252, "cards": 2, "card": "141", "cardName": "141 GB card", "perHour": 10 }
    }));
    h.load();
    h
}

#[test]
fn the_family_list_loads_and_draws() {
    let mut h = harness(false);
    assert_eq!(h.brain.calls("GET", "/api/lab/train-families").len(), 1);
    assert_eq!(h.tool.families["families"].as_array().unwrap().len(), 3);
    h.frame();
    let mut h = harness(true);
    h.frame();
}

#[test]
fn the_train_box_is_off_until_ticked_then_sends_its_answers() {
    let mut h = harness(false);
    h.with(|t, n| t.recheck(n));
    let f = h.brain.calls("POST", "/api/lab/forge/plan").last().unwrap().body["form"].clone();
    assert_eq!(f["train"]["on"], false, "off by default");
    h.tool.form.train.on = true;
    h.tool.form.train.name = "35Bob".into();
    h.with(|t, n| t.recheck(n));
    let f = h.brain.calls("POST", "/api/lab/forge/plan").last().unwrap().body["form"].clone();
    assert_eq!(f["train"], json!({ "on": true, "name": "35Bob", "nickname": "", "experts": "full", "epochs": 1.0, "hours": 0.0 }));
    assert_eq!(h.tool.check["train"]["cards"], 2);
    h.frame();
}

#[test]
fn the_purchase_card_says_how_many_cards() {
    let mut h = harness(false);
    h.brain.on("POST", "/api/lab/forge/card", json!({ "id": "big", "brains": [], "quants": "Q4_K_M", "cards": ["NVIDIA H200"], "hours": 20, "dollars": 220, "volume": 0, "problems": [],
        "train": { "name": "35Bob", "experts": "full", "family": "qwen3.5", "hours": 13.5, "cards": 2, "card": "141", "memory_gb": 252 } }));
    h.with(|t, n| t.show_card(n, "big"));
    assert_eq!(h.tool.buy["train"]["cards"], 2);
    h.frame();
}

#[test]
fn a_looked_up_model_sends_its_size_and_kind() {
    let mut h = harness(false);
    h.tool.form.brain_pick = "source".into();
    h.tool.form.brain_source.value = "Qwen/Qwen3.6-35B-A3B".into();
    h.tool.form.brain_source.looked(Ok(json!({ "ok": true, "kind": "model", "repo": "Qwen/Qwen3.6-35B-A3B", "revision": "", "file": "", "license": "apache-2.0",
        "moe": true, "arch": "Qwen3_5MoeForConditionalGeneration", "modelType": "qwen3_5_moe", "paramsB": 35.1 })));
    let out = h.tool.form.brain_source.out();
    assert_eq!((out["arch"].as_str(), out["modelType"].as_str(), out["paramsB"].as_f64()), (Some("Qwen3_5MoeForConditionalGeneration"), Some("qwen3_5_moe"), Some(35.1)));
}

#[test]
#[ignore]
fn picture() {
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let mut h = harness(false);
    h.tool.form.train.on = true;
    h.tool.form.train.name = "35Bob".into();
    h.with(|t, n| t.recheck(n));
    use egui::{Context, RawInput, Rect, Vec2};
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    for (theme, name) in [(lightsmith_ui::tokens::Theme::dark(), "forge-train-dark.png"), (lightsmith_ui::tokens::Theme::light(), "forge-train-light.png")] {
        let ctx = &Context::default();
        lightsmith_ui::install(ctx, theme);
        let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
        let (size, scale) = (Vec2::new(1280.0, 4200.0), 1.0);
        let (w, hh) = ((size.x * scale) as usize, (size.y * scale) as usize);
        let mut buf = vec![[0u8; 4]; w * hh];
        for _ in 0..5 {
            ctx.set_pixels_per_point(scale);
            let (tool, cx, pending, lab) = (&mut h.tool, &mut h.cx, &mut h.pending, &h.lab);
            let id = tool.id();
            let out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), ..Default::default() }, |ui| {
                let mut net = lightsmith_page_lab::kit::Net::new(cx, id, pending);
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    // The family list, open, then the page.
                    lightsmith_page_lab::tools::forge::families_table(ui, &tool.families.clone());
                    ui.separator();
                    tool.show(ui, &mut net, lab)
                });
            });
            let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
            r.render(&mut BufferMutRef::new(&mut buf, w, hh), &prims, &out.textures_delta, out.pixels_per_point);
        }
        let mut pm = resvg::tiny_skia::Pixmap::new(w as u32, hh as u32).unwrap();
        for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
        std::fs::create_dir_all(&dir).unwrap();
        pm.save_png(std::path::Path::new(&dir).join(name)).unwrap();
    }
}
