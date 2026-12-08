//! The Quality dials tool against the fake brain: the bodies it sends as the dials move, the heatmap cell that sets a
//! part, loading a setting from the history, and every card drawing with and without a sweep. A picture for review:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test dials -- --ignored
mod support;
use lightsmith_page_lab::tools::dials::{heat, Dials};
use serde_json::{json, Value};
use support::*;

fn view() -> Value {
    json!({
        "models": [{ "id": "qwen-35b", "name": "Qwen3.6 35B-A3B", "fileType": "BF16", "sizeGB": 67.0 }],
        "model": { "id": "qwen-35b", "name": "Qwen3.6 35B-A3B", "fileType": "BF16", "sizeGB": 67.0, "experts": 256, "used": 8, "arch": "qwen3moe" },
        "parts": [
            { "id": "attn", "label": "Attention", "layers": [0, 1], "paramsB": 1.2, "sourceGB": 2.3 },
            { "id": "exps", "label": "Experts", "layers": [0, 1], "paramsB": 31.0, "sourceGB": 57.7 },
            { "id": "embed", "label": "Word embeddings and output", "layers": [], "paramsB": 1.0, "sourceGB": 1.9 }
        ],
        "rungs": [
            { "id": "src", "label": "The model itself (BF16)", "method": "source", "bits": 16, "here": true, "healed": false, "sizeGB": 67.0 },
            { "id": "q8_0", "label": "Q8_0", "method": "stock", "bits": 8.5, "here": true, "healed": false, "sizeGB": 35.6 },
            { "id": "q4_k", "label": "Q4_K", "method": "stock", "bits": 4.5, "here": true, "healed": false, "sizeGB": 19.0 },
            { "id": "q2_k", "label": "Q2_K", "method": "stock", "bits": 2.63, "here": false, "healed": false, "sizeGB": null },
            { "id": "wb3", "label": "WickBook 3-bit", "method": "wickbook", "bits": 3, "here": false, "healed": false, "sizeGB": null }
        ],
        "base": "q8_0",
        "specs": { "wickbook": { "ready": false, "waiting": "The WickBook coder comes from the Models project." }, "trellis": { "ready": false, "waiting": "The Trellis coder comes from the Models project." }, "heal": { "ready": false, "waiting": "The heal recipe comes from the Models project." } },
        "engine": [{ "id": "expertSkip", "what": "Cut experts in the drift check", "key": "LLAMA_EXPERT_KEEP", "ask": "Load-time expert skip.", "here": false },
                   { "id": "tableKeep", "what": "Drop word-pair table row tiers", "key": "LLAMA_TABLE_KEEP", "ask": "A live row mask (A11).", "here": false }],
        "routerBias": false, "usageMap": true, "tableRows": false,
        "tiers": [{ "id": "busy", "label": "Busiest 5% of rows" }, { "id": "rare", "label": "Rarest 50%" }],
        "heldOut": { "here": true, "jobs": 65, "scored": 40, "rounds": 3 }, "lookup": true,
        "tools": { "quantize": true, "perplexity": true, "imatrix": true, "server": true }, "reference": true,
        "setting": { "parts": {}, "cut": 0, "drop": [], "heal": false, "lookup": false },
        "estimate": { "sizeGB": 35.6, "bitsPerWeight": 8.5, "problems": [], "notes": [], "cutHow": "" },
        "history": [
            { "at": 1, "setting": { "parts": { "exps": "q4_k" }, "cut": 16, "drop": [], "heal": false, "lookup": true }, "sizeGB": 21.2, "bitsPerWeight": 5.1,
              "drift": { "vs": "BF16", "ppl": 6.41, "basePpl": 6.2, "kld": 0.0312, "sameTop": 94.8, "step": 3.39, "bar": "jobs check" }, "jobs": { "score": 75, "right": 9, "of": 12 }, "notes": [] }
        ],
        "heatmap": { "by": "kind", "state": "done", "base": { "rung": "q8_0", "drift": { "kld": 0.0011 } }, "rungs": [{ "id": "q4_k", "label": "Q4_K" }],
                     "rows": [{ "id": "attn", "label": "Attention", "cells": { "q4_k": { "kld": 0.004, "sameTop": 98.7, "ppl": 6.23, "step": 0.5, "sizeGB": 34.9 } } },
                              { "id": "exps", "label": "Experts", "cells": { "q4_k": { "kld": 0.029, "sameTop": 95.0, "ppl": 6.39, "step": 3.1, "sizeGB": 20.3 } } }] },
        "busy": false
    })
}

fn harness() -> ToolHarness<Dials> {
    let mut h = ToolHarness::new(Dials::default());
    h.lab = json!({ "runs": [] });
    h.brain.on("POST", "/api/lab/dials", view());
    h.brain.on("POST", "/api/lab/dials/estimate", json!({ "sizeGB": 20.3, "bitsPerWeight": 4.9, "problems": [], "notes": [], "cutHow": "" }));
    h.brain.on("POST", "/api/lab/dials/sweep/plan", json!({ "cells": 6, "minutes": 40, "problems": [], "by": "kind", "note": "A rough guess." }));
    h.brain.on("POST", "/api/lab/dials/score", json!({ "started": { "id": "d1", "kind": "dials-score" } }));
    h.brain.on("POST", "/api/lab/dials/sweep", json!({ "started": { "id": "d2", "kind": "dials-sweep" } }));
    h.brain.on("POST", "/api/lab/dials/ladder", json!({ "started": { "id": "d3", "kind": "dials-ladder" } }));
    h.load();
    h.with(|t, n| t.pick(n, "qwen-35b"));
    h.frame();
    h
}

#[test]
fn dials_send_the_setting_and_the_heatmap_sets_a_part() {
    let mut h = harness();
    assert_eq!(h.brain.calls("POST", "/api/lab/dials").last().unwrap().body["model"], "qwen-35b");
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/sweep/plan").last().unwrap().body, json!({ "model": "qwen-35b", "by": "kind" }));
    h.with(|t, n| t.set_part(n, "exps", "q4_k"));
    h.tool.cut = 16;
    h.tool.lookup = true;
    h.with(|t, n| t.changed(n));
    let last = h.brain.calls("POST", "/api/lab/dials/estimate").last().unwrap().body.clone();
    assert_eq!(last["setting"], json!({ "parts": { "exps": "q4_k" }, "cut": 16, "drop": [], "heal": false, "lookup": true }));
    assert_eq!(h.tool.estimate["sizeGB"], 20.3);
    // A heatmap cell sets one layer of a part; Base clears it.
    h.with(|t, n| t.set_part(n, "attn.1", "q4_k"));
    assert_eq!(h.tool.parts.get("attn.1"), Some(&json!("q4_k")));
    h.with(|t, n| t.set_part(n, "attn.1", ""));
    assert!(h.tool.parts.get("attn.1").is_none());
    h.with(|t, n| t.score(n, false));
    let s = h.brain.calls("POST", "/api/lab/dials/score");
    assert_eq!(s[0].body["setting"]["parts"], json!({ "exps": "q4_k" }));
    assert_eq!(s[0].body["unload"], false);
}

#[test]
fn history_loads_a_setting_and_the_gpu_offer_comes_back() {
    let mut h = harness();
    let st = h.tool.view["history"][0]["setting"].clone();
    h.with(|t, n| t.load_setting(n, &st));
    assert_eq!((h.tool.cut, h.tool.lookup), (16, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/estimate").last().unwrap().body["setting"]["parts"], json!({ "exps": "q4_k" }));
    h.brain.on("POST", "/api/lab/dials/sweep", json!({ "needUnload": true, "names": ["Qwen 4"] }));
    h.tool.by = "layer".into();
    h.with(|t, n| t.sweep(n, false));
    assert!(h.tool.unload.is_some());
    h.frame();
    h.with(|t, n| t.sweep(n, true));
    let s = h.brain.calls("POST", "/api/lab/dials/sweep");
    assert_eq!(s.last().unwrap().body, json!({ "model": "qwen-35b", "by": "layer", "unload": true }));
    h.tool.make = vec!["q2_k".into()];
    h.with(|t, n| t.ladder(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/ladder")[0].body["rungs"], json!(["q2_k"]));
    assert!(h.tool.make.is_empty(), "the ticks clear once the job started");
}

#[test]
fn every_card_draws_with_and_without_a_sweep() {
    let mut h = harness();
    h.frame();
    let mut v = view();
    v["heatmap"] = Value::Null;
    v["history"] = json!([]);
    v["estimate"]["problems"] = json!(["Make these rungs first: Q2_K."]);
    h.brain.on("POST", "/api/lab/dials", v);
    h.load();
    h.frame();
    h.brain.on("POST", "/api/lab/dials", json!({ "models": [] }));
    h.load();
    h.frame();
}

#[test]
fn heat_runs_from_the_surface_to_danger() {
    let t = lightsmith_ui::tokens::Theme::dark();
    assert_eq!(heat(&t, 0.0, 0.03), t.surface2);
    assert_eq!(heat(&t, 0.03, 0.03), t.danger);
    let mid = heat(&t, 0.003, 0.03);
    assert!(mid != t.surface2 && mid != t.danger);
}

#[test]
#[ignore]
fn pictures() {
    use egui::{Context, RawInput, Rect, Vec2};
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    use lightsmith_page_lab::kit::Tool;
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let mut h = harness();
    h.with(|t, n| t.set_part(n, "exps", "q4_k"));
    let ctx = &Context::default();
    lightsmith_ui::install(ctx, lightsmith_ui::tokens::Theme::dark());
    let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let (size, scale) = (Vec2::new(1280.0, 1500.0), 2.0);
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
    pm.save_png(std::path::Path::new(&dir).join("quality-dials.png")).unwrap();
}
