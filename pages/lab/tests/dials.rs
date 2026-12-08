//! The Quality dials tool against the fake brain: the spec setting it builds as the dials move, the jobs it starts,
//! loading and naming measured settings, and every card drawing (map, expert grid, compare, empty). A picture for review:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test dials -- --ignored
mod support;
use lightsmith_page_lab::tools::dials::{heat, key_pick, part_group, pick_key, Dials};
use serde_json::{json, Value};
use support::*;

fn view() -> Value {
    json!({
        "models": [{ "id": "qwen-35b", "name": "Qwen3.6 35B-A3B", "fileType": "BF16", "sizeGB": 67.0 }],
        "model": { "id": "qwen-35b", "name": "Qwen3.6 35B-A3B", "fileType": "BF16", "sizeGB": 67.0, "experts": 8, "used": 2, "layers": 2, "arch": "qwen3moe", "parent": "ab".repeat(32) },
        "parts": [
            { "name": "token_embd", "kind": "token", "layer": null, "experts": 0 },
            { "name": "per_layer_token_embd", "kind": "wordpair", "layer": null, "experts": 0 },
            { "name": "blk.0.attn_q", "kind": "attn_q", "layer": 0, "experts": 0 },
            { "name": "blk.0.ffn_up_exps", "kind": "ffn_up_exps", "layer": 0, "experts": 8 },
            { "name": "blk.1.attn_q", "kind": "attn_q", "layer": 1, "experts": 0 },
            { "name": "blk.1.ffn_up_exps", "kind": "ffn_up_exps", "layer": 1, "experts": 8 }
        ],
        "pieces": [
            { "method": "stock", "type": "Q8_0", "bits": 8.5, "have": 6, "of": 6 },
            { "method": "stock", "type": "Q4_K", "bits": 4.5, "have": 6, "of": 6 },
            { "method": "stock", "type": "Q2_K", "bits": 2.63, "have": 0, "of": 6 },
            { "method": "trellis", "type": "TRL3", "have": 0, "of": 6 }
        ],
        "specs": { "cache": { "ready": false, "waiting": "The Models project's pieces program is not in the Lab yet." }, "heal": { "ready": false, "waiting": "Heal waits." } },
        "asks": [{ "id": "A4", "what": "Load-time expert skip", "here": false }, { "id": "A11", "what": "Word-pair table row mask", "here": false }],
        "usage": [[5, 1, 9, 7, 0, 3, 2, 8], [2, 8, 0, 6, 1, 1, 1, 1]],
        "tools": { "quantize": true, "perplexity": true, "imatrix": true, "server": true },
        "quickJobs": { "ids": ["a", "b"], "missing": ["b"], "runnable": 1, "toolJobs": 0, "runner": false },
        "setting": { "version": 1, "parent": "ab", "base": { "method": "stock", "type": "Q8_0" } }, "hash": "0123456789abcdef",
        "plan": { "sizeGB": 35.6, "bitsPerWeight": 8.5, "problems": [], "notes": [], "picks": { "token_embd": "Q8_0", "blk.0.attn_q": "Q8_0", "blk.0.ffn_up_exps": "Q8_0" } },
        "run": { "hash": "0123456789abcdef", "drift": { "kld": 0.0012, "pm": 0.0001, "sameTop": 99.1, "sizeGB": 35.6 }, "verdict": { "drift": "same" }, "base": { "type": "Q8_0", "drift": { "kld": 0.0012, "pm": 0.0001, "sameTop": 99.1 } } },
        "runs": [
            { "hash": "0123456789abcdef", "setting": { "base": { "method": "stock", "type": "Q8_0" } }, "drift": { "kld": 0.0012, "pm": 0.0001, "sameTop": 99.1, "sizeGB": 35.6 }, "verdict": { "drift": "same" } },
            { "hash": "fedcba9876543210", "name": "Experts Q4", "setting": { "base": { "method": "stock", "type": "Q8_0" }, "groups": [{ "group": "experts", "pick": { "method": "stock", "type": "Q4_K" } }], "lookup": true },
              "drift": { "kld": 0.031, "pm": 0.0004, "sameTop": 95.0, "sizeGB": 20.1 }, "verdict": { "drift": "further" }, "jobsVerdict": { "verdict": "ok", "passed": 10, "of": 12 }, "result": "drop" }
        ],
        "sweeps": [{ "id": "s1", "mode": "lower", "by": "layer", "toWords": "Q4_K", "state": "done", "start": { "kld": 0.0012 },
                     "rows": [{ "id": "layer:0", "label": "Layer 0", "kld": 0.004, "delta": 0.0028, "sizeGB": 34.0 }, { "id": "layer:1", "label": "Layer 1", "kld": 0.02, "delta": 0.0188, "sizeGB": 34.0 }] }],
        "bar": { "type": "Q8_0", "result": { "drift": { "kld": 0.0012, "pm": 0.0001, "sameTop": 99.1 } } },
        "busy": false
    })
}

fn harness() -> ToolHarness<Dials> {
    let mut h = ToolHarness::new(Dials::default());
    h.lab = json!({ "runs": [] });
    h.brain.on("POST", "/api/lab/dials", view());
    h.brain.on("POST", "/api/lab/dials/estimate", json!({ "sizeGB": 20.3, "bitsPerWeight": 4.9, "problems": [], "notes": [], "picks": {}, "run": null, "bar": null }));
    h.brain.on("POST", "/api/lab/dials/sweep/plan", json!({ "cells": 2, "minutes": 4, "problems": [], "by": "layer", "note": "A rough guess." }));
    h.brain.on("POST", "/api/lab/dials/drift", json!({ "started": { "id": "d1", "kind": "dials-drift" } }));
    h.brain.on("POST", "/api/lab/dials/jobs", json!({ "started": { "id": "d2", "kind": "dials-jobs" } }));
    h.brain.on("POST", "/api/lab/dials/sweep", json!({ "started": { "id": "d3", "kind": "dials-sweep" } }));
    h.brain.on("POST", "/api/lab/dials/fill", json!({ "started": { "id": "d4", "kind": "dials-fill" } }));
    h.brain.on("POST", "/api/lab/dials/save", json!({ "started": { "id": "d5", "kind": "dials-save" } }));
    h.brain.on("POST", "/api/lab/dials/name", json!({ "hash": "0123456789abcdef", "name": "Mine" }));
    h.load();
    h.with(|t, n| t.pick(n, "qwen-35b"));
    h.frame();
    h
}

#[test]
fn dials_build_the_spec_setting() {
    let mut h = harness();
    assert_eq!(h.brain.calls("POST", "/api/lab/dials").last().unwrap().body["model"], "qwen-35b");
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/sweep/plan").last().unwrap().body["by"], "layer");
    assert_eq!(pick_key(&json!({ "method": "stock", "type": "Q4_K" })), "stock:Q4_K");
    assert_eq!(key_pick("full"), json!({ "method": "full" }));
    h.with(|t, n| t.set_base(n, "stock:Q4_K"));
    h.with(|t, n| t.set_group(n, "experts", "stock:Q2_K"));
    h.with(|t, n| t.set_group(n, "attn", "full"));
    h.with(|t, n| t.set_group(n, "experts", "stock:Q4_K"));
    h.with(|t, n| t.set_part(n, "blk.1.attn_q", "stock:Q8_0"));
    h.with(|t, n| t.set_cut(n, 0, 4, true));
    h.with(|t, n| t.set_cut(n, 1, 2, true));
    h.with(|t, n| t.set_cut(n, 1, 2, false));
    h.with(|t, n| t.set_switch(n, "lookup", true));
    h.with(|t, n| t.set_keep_top(n, 20));
    let last = h.brain.calls("POST", "/api/lab/dials/estimate").last().unwrap().body.clone();
    assert_eq!(last["setting"], json!({
        "base": { "method": "stock", "type": "Q4_K" },
        "groups": [{ "group": "attn", "pick": { "method": "full" } }, { "group": "experts", "pick": { "method": "stock", "type": "Q4_K" } }],
        "parts": { "blk.1.attn_q": { "method": "stock", "type": "Q8_0" } },
        "experts": { "cut": [{ "layer": 0, "expert": 4 }] },
        "lookup": true,
        "tables": { "keep_top": 20 }
    }));
    assert_eq!(h.tool.estimate["sizeGB"], 20.3);
    h.with(|t, n| t.set_group(n, "attn", ""));
    h.with(|t, n| t.set_part(n, "blk.1.attn_q", ""));
    h.with(|t, n| t.set_cut(n, 0, 4, false));
    h.with(|t, n| t.set_keep_top(n, 100));
    h.with(|t, n| t.set_switch(n, "lookup", false));
    assert_eq!(h.tool.setting, json!({ "base": { "method": "stock", "type": "Q4_K" }, "groups": [{ "group": "experts", "pick": { "method": "stock", "type": "Q4_K" } }] }));
    h.with(|t, n| t.drift(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/drift")[0].body, json!({ "model": "qwen-35b", "setting": h.tool.setting, "unload": false }));
    h.with(|t, n| t.jobs(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/jobs")[0].body["setting"], h.tool.setting);
}

#[test]
fn runs_load_name_and_the_gpu_offer_comes_back() {
    let mut h = harness();
    let st = h.tool.view["runs"][1]["setting"].clone();
    h.with(|t, n| t.load_setting(n, &st));
    assert_eq!(h.tool.setting["lookup"], true);
    h.with(|t, n| t.name_run(n, "0123456789abcdef", "Mine"));
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/name")[0].body, json!({ "model": "qwen-35b", "hash": "0123456789abcdef", "name": "Mine" }));
    h.brain.on("POST", "/api/lab/dials/sweep", json!({ "needUnload": true, "names": ["Qwen 4"] }));
    h.tool.by = "kind".into();
    h.tool.to = "stock:Q4_K".into();
    h.with(|t, n| t.sweep(n, false));
    assert!(h.tool.unload.is_some());
    h.frame();
    h.with(|t, n| t.sweep(n, true));
    let s = h.brain.calls("POST", "/api/lab/dials/sweep");
    assert_eq!(s.last().unwrap().body["unload"], true);
    assert_eq!((s.last().unwrap().body["by"].clone(), s.last().unwrap().body["to"].clone(), s.last().unwrap().body["mode"].clone()), (json!("kind"), json!({ "method": "stock", "type": "Q4_K" }), json!("lower")));
    h.tool.fill = vec!["Q2_K".into()];
    h.with(|t, n| t.fill_pieces(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/fill")[0].body["types"], json!(["Q2_K"]));
    assert!(h.tool.fill.is_empty(), "the ticks clear once the job started");
    h.tool.save_name = "Experts Q4".into();
    h.with(|t, n| t.save(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/dials/save")[0].body["name"], "Experts Q4");
}

#[test]
fn every_card_draws_with_cells_open_and_two_compared() {
    let mut h = harness();
    h.tool.open = "experts:1".into();
    h.tool.compare = vec!["0123456789abcdef".into(), "fedcba9876543210".into()];
    h.frame();
    h.tool.open = "blk.0.attn_q".into();
    h.frame();
    let mut v = view();
    v["sweeps"] = json!([]);
    v["runs"] = json!([]);
    v["run"] = Value::Null;
    v["plan"]["problems"] = json!(["Fill these pieces first: Q2_K."]);
    v["quickJobs"] = json!({ "ids": ["a", "b"], "missing": ["a", "b"], "runnable": 0, "toolJobs": 2, "runner": false });
    h.brain.on("POST", "/api/lab/dials", v);
    h.tool.estimate = Value::Null;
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
    assert_eq!((part_group("attn_q"), part_group("ffn_up_exps"), part_group("ffn_down_shexp"), part_group("ssm_out")), ("attn", "experts", "ffn", "linattn"));
}

#[test]
#[ignore]
fn pictures() {
    use egui::{Context, RawInput, Rect, Vec2};
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    use lightsmith_page_lab::kit::Tool;
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let mut h = harness();
    h.tool.open = "experts:1".into();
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
