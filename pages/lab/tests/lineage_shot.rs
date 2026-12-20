//! A picture of Steps and pipelines with run lineage in Compare, the Lesson ledger and Model provenance, for review:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test lineage_shot -- --ignored
mod support;
use lightsmith_page_lab::tools::steps::Steps;
use serde_json::json;
use support::*;

fn shot(h: &mut ToolHarness<Steps>, file: &str) {
    use egui::{Context, RawInput, Rect, Vec2};
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    use lightsmith_page_lab::kit::Tool;
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let ctx = &Context::default();
    lightsmith_ui::install(ctx, lightsmith_ui::tokens::Theme::dark());
    let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let (size, scale) = (Vec2::new(1280.0, 2300.0), 2.0);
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
    pm.save_png(std::path::Path::new(&dir).join(file)).unwrap();
}

#[test]
#[ignore]
fn pictures() {
    let mut h = ToolHarness::new(Steps::default());
    h.brain.on("GET", "/api/lab/steps", json!({ "stages": [], "steps": [], "sets": [], "job": null }));
    h.brain.on("GET", "/api/lab/pipelines", json!({ "pipelines": [] }));
    h.brain.on("GET", "/api/lab/runs", json!({ "runs": [
        { "id": "run-2", "name": "LoRA", "state": "done", "started": "2026-12-02T10:00:00Z", "ended": "2026-12-02T12:04:00Z", "bob": "0.4.0", "inputs": [ { "kind": "brain", "id": "sha256:2b7c90e1aa41" }, { "kind": "lessons", "id": "sha256:9f31c0d2e8b7" } ], "outputs": [ { "kind": "adapter", "id": "sha256:51aa0e9d3c27" } ], "settings": { "method": "qlora", "rank": 16 }, "scores": { "quiz": 74 }, "cost": { "usd": 3.12, "card": "A100 80 GB", "hours": 2 } },
        { "id": "run-1", "name": "Distillation", "state": "done", "started": "2026-12-01T09:00:00Z", "ended": "2026-12-01T10:30:00Z", "bob": "0.4.0", "inputs": [ { "kind": "lessons", "id": "sha256:9f31c0d2e8b7" } ], "outputs": [], "settings": { "rank": 8 }, "scores": { "quiz": 71 }, "cost": null } ] }));
    h.brain.on("GET", "/api/lab/lineage", json!({
        "runs": {
            "run-2": { "parent": { "name": "qwen3-4b-q8_0.gguf", "id": "sha256:2b7c90e1aa41" }, "lessons": [ { "name": "Coding, scrubbed", "id": "sha256:9f31c0d2e8b7" } ], "method": { "name": "LoRA", "role": "training", "how": "qlora" }, "cost": { "usd": 3.12, "card": "A100 80 GB", "hours": 2 }, "madeFrom": [ { "kind": "lessons", "id": "sha256:9f31c0d2e8b7", "stepName": "PII scrub", "run": "run-0" } ] },
            "run-1": { "parent": { "name": "qwen3-4b-cut.gguf", "id": null }, "lessons": [ { "name": "Coding, scrubbed", "id": "sha256:9f31c0d2e8b7" } ], "method": { "name": "Distillation", "role": "healing", "how": "" }, "cost": null, "madeFrom": [ { "kind": "lessons", "id": "sha256:9f31c0d2e8b7", "stepName": "PII scrub", "run": "run-0" } ] } },
        "sets": [
            { "id": "a", "name": "Coding, scrubbed", "count": 1200, "hash": "sha256:9f31c0d2e8b7", "split": { "training": 402, "healing": 798 }, "scored": true, "passed": 951, "failed": 87, "unscored": 162, "neverTrain": false, "runs": { "training": 1, "healing": 1, "other": 0 } },
            { "id": "b", "name": "Chats, Nov 8 to 14", "count": 640, "hash": "sha256:c3d4e5f60718", "split": { "training": 211, "healing": 429 }, "scored": false, "neverTrain": true, "runs": { "training": 0, "healing": 0, "other": 0 } } ],
        "models": {
            "qwen3-4b-q8_0.gguf": { "name": "qwen3-4b-q8_0.gguf", "found": true, "kind": "gguf", "repoGuess": "FineTuner/Coder-4B",
                "file": { "author": "", "organization": "", "quantizedBy": "QuantFolk", "license": "apache-2.0", "licenseName": "", "sourceRepo": "FineTuner/Coder-4B", "sourceUrl": "", "bases": [ { "name": "Qwen3 4B", "organization": "Qwen", "repo": "Qwen/Qwen3-4B" } ], "datasets": [] },
                "safety": { "template": "passed", "problem": "", "notes": [], "blocked": [] }, "usedBy": [ { "run": "run-2", "name": "LoRA" } ],
                "hub": { "at": "2026-12-08T06:30:00.000Z", "repo": "FineTuner/Coder-4B", "stopped": "", "chain": [
                    { "repo": "FineTuner/Coder-4B", "author": "FineTuner", "commit": "0123456789abcdef", "license": "apache-2.0", "bases": [ { "repo": "Qwen/Qwen3-4B", "relation": "finetune", "blocked": false } ], "error": "" },
                    { "repo": "Qwen/Qwen3-4B", "author": "Qwen", "commit": "fedcba9876543210", "license": "apache-2.0", "bases": [ { "repo": "Qwen/Qwen3-4B-Base", "relation": "finetune", "blocked": false } ], "error": "" },
                    { "repo": "Qwen/Qwen3-4B-Base", "author": "Qwen", "commit": "aaaa000011", "license": "apache-2.0", "bases": [], "error": "" } ] } },
            "qwen3-4b-cut.gguf": { "name": "qwen3-4b-cut.gguf", "found": true, "kind": "gguf", "repoGuess": "",
                "file": { "author": "", "organization": "", "quantizedBy": "", "license": "", "licenseName": "", "sourceRepo": "", "sourceUrl": "", "bases": [], "datasets": [] },
                "safety": { "template": "refused", "problem": "a download command (curl)", "notes": [], "blocked": [] }, "usedBy": [ { "run": "run-1", "name": "Distillation" } ], "hub": null } },
        "splitRule": "Each lesson goes to training or to healing by the SHA-256 of its line: about a third trains, two-thirds heal. The same lesson always lands on the same side." }));
    h.load();
    h.tool.picked = ["run-1".to_string(), "run-2".to_string()].into_iter().collect();
    h.tool.comparing = true;
    shot(&mut h, "lab-run-lineage.png");
}
