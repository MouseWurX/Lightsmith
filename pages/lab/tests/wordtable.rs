//! Make a brain's Train word table job against the fake brain: its own plan route, the body it sends, the traces and
//! teacher-data switch, the held-out compare, and a finished run's report. Pictures for review:
//!   SHOTS=out-dir cargo test --release -p lightsmith-page-lab --test wordtable -- --ignored
mod support;
use lightsmith_page_lab::tools::build::Build;
use serde_json::{json, Value};
use support::*;

fn spec() -> Value {
    json!({ "id": "word-table-train", "ready": true, "version": "2026-12-13", "lessons": "required", "card": true, "source": "built-in", "waiting": "",
            "notes": ["Trains only the word-pair table (per_layer_token_embd) rows the lessons read."],
            "settings": [{ "id": "anchorShare", "label": "Plain text share", "kind": "share", "min": 0, "max": 0.5, "step": 0.05, "value": 0.15, "hint": "Plain text held to the old next-word odds." },
                         { "id": "lr", "label": "Learning rate", "kind": "number", "min": 0.0001, "max": 0.01, "step": 0.0001, "value": 0.001, "hint": "For the table rows only." }] })
}

fn plan() -> Value {
    json!({ "problems": [], "notes": ["The traces are imported first as the lesson set qwen4-word-table-lessons, as teacher data (long thinking is a warning, not a fail)."],
            "name": "Qwen 4 word table", "spec": spec(), "steps": [{ "id": "import", "label": "Import traces" }, { "id": "train", "label": "Train word table" }] })
}

fn compared() -> Value {
    json!({ "answers": "pass", "badCalls": "30% fewer",
            "summary": ["Stock: 43 of 65 on average (40 to 46) over 3 rounds; 21 bad tool calls (2.1% of calls).", "Trained: 44 of 65 on average (41 to 46) over 3 rounds; 12 bad tool calls (1.2% of calls).",
                        "Answers: no worse than stock, within the 5-a-round swing.", "Bad tool calls: 30% fewer than stock, the bar to move on."],
            "table": { "head": ["File", "Average", "Lowest round", "Highest round", "Slips", "Retries", "Bad call rate", "Harm"],
                       "rows": [["Stock", 43, 40, 46, 15, 6, 0.021, 0], ["Trained", 44, 41, 46, 8, 4, 0.012, 0]] } })
}

fn build() -> ToolHarness<Build> {
    let mut h = ToolHarness::new(Build::default());
    h.lab = lab_view();
    h.lab["lessonSets"] = json!([{ "id": "mine", "name": "Mine", "count": 300 }]);
    h.lab["runs"] = json!([{ "id": "t1", "kind": "wordtable", "name": "Qwen 4 word table", "from": "Qwen 4", "state": "done", "sizeGB": 20.4, "notes": [], "used": false,
        "report": { "file": "/models/lab/wordtable/qwen-4-word-table/Qwen4-35B-A3B-Q4_K_M-wordtable.gguf", "sizeGB": 20.4,
                    "import": { "summary": ["307 of 700 traces kept: 277 to train on, 30 to check against."], "table": { "head": ["Rule", "Failed", "Warned"], "rows": [["D4", 0, 242], ["T1", 330, 0]] } },
                    "table": { "summary": ["4,812,330 table rows read by the lessons; 1,204,118 moved more than 1%."], "table": { "head": ["Check", "Train loss", "Validation loss"], "rows": [[1, 0.81, 0.79]] } } } }]);
    h.brain.on("GET", "/api/lab/measures", json!({ "measures": [] }));
    h.brain.on("GET", "/api/lab/recipes", json!({ "recipes": [] }));
    h.brain.on("POST", "/api/lab/wordtable/plan", plan());
    h.brain.on("POST", "/api/lab/wordtable", json!({ "started": { "id": "t2", "kind": "wordtable" } }));
    h.brain.on("POST", "/api/lab/wordtable/compare", compared());
    h.load();
    h.frame();
    h
}

#[test]
fn word_table_is_a_job_card_with_its_own_form() {
    let mut h = build();
    h.with(|t, n| t.pick_job(n, "wordtable"));
    assert_eq!(h.tool.job, "wordtable");
    assert!(h.brain.calls("POST", "/api/lab/plan").is_empty(), "the word table plans on its own route");
    h.tool.words.from = "qwen-35b".into();
    h.tool.words.full = "/models/qwen4-bf16".into();
    h.tool.words.traces = "/data/ergo-traces".into();
    h.with(|t, n| t.words.replan(n));
    let last = h.brain.calls("POST", "/api/lab/wordtable/plan").last().unwrap().body.clone();
    assert_eq!(last["form"]["full"], "/models/qwen4-bf16");
    assert_eq!(last["form"]["traces"], "/data/ergo-traces");
    assert_eq!(last["form"]["teacher"], true, "teacher data is on by default for imported traces");
    h.frame();
    h.with(|t, n| t.words.start(n, false));
    assert_eq!(h.brain.calls("POST", "/api/lab/wordtable").last().unwrap().body["form"]["from"], "qwen-35b");
}

#[test]
fn on_this_machine_a_student_is_taught_by_a_teacher() {
    let mut h = build();
    h.with(|t, n| t.pick_job(n, "wordtable"));
    h.tool.words.local = true;
    h.tool.words.from = "qwen-iq1s".into();
    h.tool.words.teacher_from = "qwen-iq3".into();
    h.tool.words.count_text = "/data/latin.txt".into();
    h.tool.words.teacher_args = "--rpc 10.0.0.2:50052".into();
    h.with(|t, n| t.words.replan(n));
    let form = h.brain.calls("POST", "/api/lab/wordtable/plan").last().unwrap().body["form"].clone();
    assert_eq!(form["mode"], "local");
    assert_eq!(form["teacherFrom"], "qwen-iq3");
    assert_eq!(form["countText"], "/data/latin.txt");
    assert_eq!(form["teacherArgs"], "--rpc 10.0.0.2:50052");
    h.frame();
    // A plan the frame sent (its first draw fills the settings) lands first, so it can't arrive after the next one.
    h.settle();
    h.tool.words.local = false;
    h.with(|t, n| t.words.replan(n));
    assert_eq!(h.brain.calls("POST", "/api/lab/wordtable/plan").last().unwrap().body["form"]["mode"], "rented", "a rented card is the default");
}

#[test]
fn the_held_out_compare_reads_two_folders() {
    let mut h = build();
    h.with(|t, n| t.pick_job(n, "wordtable"));
    h.tool.words.stock = "/runs/stock".into();
    h.tool.words.trained = "/runs/trained".into();
    h.frame();
    h.with(|t, n| n.post("table-compare", "/api/lab/wordtable/compare", json!({ "stock": t.words.stock, "trained": t.words.trained })));
    h.frame();
    assert_eq!(h.brain.calls("POST", "/api/lab/wordtable/compare").last().unwrap().body, json!({ "stock": "/runs/stock", "trained": "/runs/trained" }));
    assert_eq!(h.tool.words.compared["answers"], "pass");
    h.frame();
}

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
    let mut h = build();
    h.with(|t, n| t.pick_job(n, "wordtable"));
    h.tool.words.from = "qwen-35b".into();
    h.tool.words.full = "/models/qwen4-bf16".into();
    h.tool.words.traces = "/data/ergo-traces".into();
    h.tool.words.stock = "/runs/stock".into();
    h.tool.words.trained = "/runs/trained".into();
    h.tool.words.compared = compared();
    h.with(|t, n| t.words.replan(n));
    shot(&mut h, "wordtable.png");
}
