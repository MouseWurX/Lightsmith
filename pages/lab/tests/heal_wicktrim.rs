//! Make a brain's heal form (under a finished build job) and WickTrim job against the fake brain: the bodies each
//! sends, the recipe's waiting state, and Start greyed until the plan has no problems. Pictures for review:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test heal_wicktrim -- --ignored
mod support;
use lightsmith_page_lab::tools::build::Build;
use serde_json::{json, Value};
use support::*;

fn waiting_spec(id: &str) -> Value {
    json!({ "id": id, "ready": false, "version": "", "lessons": "required", "card": true, "notes": [], "source": "built-in",
            "waiting": "The recipe comes from the Models project and is not in the Lab yet. Start opens once the recipe arrives.",
            "settings": if id == "heal" { json!([{ "id": "wikiShare", "label": "Neutral text share", "kind": "share", "min": 0, "max": 0.5, "step": 0.05, "value": 0.25, "hint": "Plain encyclopedia text mixed in." }]) } else { json!([]) } })
}

fn view() -> Value {
    let mut v = lab_view();
    v["brains"][0]["facts"]["fullSize"] = json!(true);
    v["lessonSets"] = json!([{ "id": "mine", "name": "Mine", "count": 300 }]);
    v["runs"] = json!([
        { "id": "r1", "kind": "make", "name": "Qwen 35B 64", "from": "Qwen3.6 35B-A3B", "state": "done", "sizeGB": 11.4, "notes": [], "used": false,
          "report": { "made": { "score": 70, "tps": 41, "parts": {} }, "from": { "score": 74, "tps": 30, "parts": {} }, "sizeGB": 11.4, "fromGB": 20.1 } },
        { "id": "h1", "kind": "heal", "name": "Qwen 35B 64 healed", "from": "Qwen 35B 64", "state": "done", "sizeGB": 11.4, "notes": [], "used": false,
          "report": { "heal": { "summary": ["Held-out loss 0.40 to 0.36."], "table": { "head": ["", "Before", "After"], "rows": [["KLD", 0.1, 0.05]] } },
                      "made": { "score": 73, "tps": 41, "parts": {} }, "from": { "score": 70, "tps": 41, "parts": {} }, "sizeGB": 11.4, "fromGB": 11.4 } },
        { "id": "w1", "kind": "wicktrim", "name": "Qwen 35B WickTrim", "from": "Qwen3.6 35B-A3B", "state": "running", "stepLabel": "Plan cuts and bits, write WQH files: Measuring drift", "progress": 40, "notes": [] }
    ]);
    v
}

fn heal_plan(ready: bool) -> Value {
    let mut spec = waiting_spec("heal");
    spec["ready"] = json!(ready);
    json!({ "problems": if ready { json!([]) } else { json!([spec["waiting"]]) }, "notes": ["Tunes only the squeezed file's scales and norms."], "name": "Qwen 35B 64 healed",
            "spec": spec, "steps": [{ "id": "heal", "label": "Heal scales and norms" }, { "id": "test", "label": "Lab test of the healed model" }],
            "source": { "id": "r1", "name": "Qwen 35B 64" }, "out": "/models/lab/qwen-35b-64/qwen-35b-64-Q4_K_M-healed.gguf" })
}

fn wick_plan(ready: bool) -> Value {
    let spec = { let mut s = waiting_spec("wicktrim"); s["ready"] = json!(ready); s };
    json!({ "problems": if ready { json!([]) } else { json!([spec["waiting"]]) }, "notes": [], "name": "Qwen3.6 35B-A3B WickTrim", "spec": spec,
            "steps": [{ "id": "wicktrim", "label": "Plan cuts and bits, write WQH files" }], "sizeGB": 20.1, "experts": 128, "budgetGB": 10, "against": "bf16", "cuts": true,
            "against_choices": [{ "id": "bf16", "label": "The full-size file (BF16 or F16)" }, { "id": "q8_0", "label": "A Q8_0 made from it" }] })
}

fn build(ready: bool) -> ToolHarness<Build> {
    let mut h = ToolHarness::new(Build::default());
    h.lab = view();
    h.brain.on("GET", "/api/lab/measures", json!({ "measures": [] }));
    h.brain.on("GET", "/api/lab/recipes", json!({ "recipes": [] }));
    h.brain.on("POST", "/api/lab/heal/plan", heal_plan(ready));
    h.brain.on("POST", "/api/lab/wicktrim/plan", wick_plan(ready));
    h.brain.on("POST", "/api/lab/heal", json!({ "started": { "id": "h2", "kind": "heal" } }));
    h.brain.on("POST", "/api/lab/wicktrim", json!({ "started": { "id": "w2", "kind": "wicktrim" } }));
    h.load();
    h.frame();
    h
}

#[test]
fn heal_opens_under_a_build_job_and_plans_with_the_form() {
    let mut h = build(false);
    h.with(|t, n| t.heal.toggle(n, "r1"));
    let plans = h.brain.calls("POST", "/api/lab/heal/plan");
    assert_eq!(plans.last().unwrap().body, json!({ "run": "r1", "form": { "name": "", "lessons": "", "settings": {} } }));
    assert_eq!(h.tool.heal.name, "Qwen 35B 64 healed");
    h.frame();
    h.tool.heal.lessons = "mine".into();
    h.tool.heal.settings.insert("wikiShare".into(), json!(0.3));
    h.with(|t, n| t.heal.replan(n));
    let last = h.brain.calls("POST", "/api/lab/heal/plan").last().unwrap().body.clone();
    assert_eq!(last["form"], json!({ "name": "Qwen 35B 64 healed", "lessons": "mine", "settings": { "wikiShare": 0.3 } }));
    // Pressing the button again closes it.
    h.with(|t, n| t.heal.toggle(n, "r1"));
    assert!(h.tool.heal.run.is_empty());
}

#[test]
fn heal_starts_with_the_same_form_and_closes() {
    let mut h = build(true);
    h.with(|t, n| t.heal.toggle(n, "r1"));
    h.tool.heal.lessons = "mine".into();
    h.with(|t, n| t.heal.start(n, false));
    let s = h.brain.calls("POST", "/api/lab/heal");
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].body["run"], "r1");
    assert_eq!(s[0].body["form"]["lessons"], "mine");
    assert_eq!(s[0].body["unload"], false);
    assert!(h.tool.heal.run.is_empty(), "the form closes once the job started");
}

#[test]
fn heal_asks_before_unloading_the_chat_model() {
    let mut h = build(true);
    h.brain.on("POST", "/api/lab/heal", json!({ "needUnload": true, "names": ["Qwen 4"] }));
    h.with(|t, n| t.heal.toggle(n, "r1"));
    h.with(|t, n| t.heal.start(n, false));
    assert_eq!(h.tool.heal.ask_unload, ["Qwen 4"]);
    h.frame();
    h.with(|t, n| t.heal.start(n, true));
    assert_eq!(h.brain.calls("POST", "/api/lab/heal").last().unwrap().body["unload"], true);
}

#[test]
fn wicktrim_is_a_job_card_with_its_own_form() {
    let mut h = build(false);
    h.with(|t, n| t.pick_job(n, "wicktrim"));
    assert_eq!(h.tool.job, "wicktrim");
    assert!(h.brain.calls("POST", "/api/lab/plan").is_empty(), "WickTrim plans on its own route");
    h.tool.wick.from = "qwen-35b".into();
    h.with(|t, n| t.wick.replan(n));
    // A new model starts the budget at half its size.
    assert_eq!(h.tool.wick.budget_gb, 10.1);
    let last = h.brain.calls("POST", "/api/lab/wicktrim/plan").last().unwrap().body.clone();
    assert_eq!(last["form"]["from"], "qwen-35b");
    assert_eq!(last["form"]["budgetGB"], 10.1);
    assert_eq!(last["form"]["against"], "bf16");
    assert_eq!(last["form"]["cuts"], true);
    h.frame();
    h.with(|t, n| t.wick.start(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/wicktrim").last().unwrap().body["form"]["from"], "qwen-35b");
}

#[test]
fn every_part_draws_ready_or_waiting_and_on_a_failed_plan() {
    for ready in [false, true] {
        let mut h = build(ready);
        h.with(|t, n| t.heal.toggle(n, "r1"));
        h.frame();
        h.with(|t, n| t.pick_job(n, "wicktrim"));
        h.frame();
    }
    let mut h = build(false);
    h.brain.fail("POST", "/api/lab/heal/plan", 500, "broken");
    h.with(|t, n| t.heal.toggle(n, "r1"));
    assert_eq!(h.tool.heal.plan["problems"], json!(["broken"]));
    h.frame();
}

// ---- pictures for review

fn shot(h: &mut ToolHarness<Build>, file: &str) {
    use egui::{Context, RawInput, Rect, Vec2};
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    use lightsmith_page_lab::kit::Tool;
    let Ok(dir) = std::env::var("SHOTS") else { return };
    let ctx = &Context::default();
    lightsmith_ui::install(ctx, lightsmith_ui::tokens::Theme::dark());
    let r = &mut EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let (size, scale) = (Vec2::new(1280.0, 1000.0), 2.0);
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
    let mut h = build(false);
    h.with(|t, n| t.heal.toggle(n, "r1"));
    h.tool.heal.lessons = "mine".into();
    shot(&mut h, "heal-waiting.png");
    let mut h = build(true);
    h.with(|t, n| t.heal.toggle(n, "r1"));
    h.tool.heal.lessons = "mine".into();
    shot(&mut h, "heal-ready.png");
    let mut h = build(false);
    h.lab["runs"] = json!([]);
    h.with(|t, n| t.pick_job(n, "wicktrim"));
    h.tool.wick.from = "qwen-35b".into();
    h.tool.wick.lessons = "mine".into();
    h.with(|t, n| t.wick.replan(n));
    shot(&mut h, "wicktrim-waiting.png");
}
