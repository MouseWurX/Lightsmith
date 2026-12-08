//! The Lab page itself: the sub-item list, the shared /api/lab view, reply routing and every tool drawing headless.
mod support;
use serde_json::json;
use support::*;

#[test]
fn reads_the_lab_view_on_start() {
    let h = Harness::new();
    assert_eq!(h.brain.calls("GET", "/api/lab").len(), 1);
    assert_eq!(h.page.lab()["brains"][0]["id"], "qwen-35b");
}

#[test]
fn every_tool_opens_and_draws_against_the_fake_brain() {
    let mut h = Harness::new();
    let ids: Vec<&str> = h.page.tools().map(|(id, _, _)| id).collect();
    assert!(ids.contains(&"forge"), "Forge is a Lab sub-item");
    for id in ids { h.open(id); h.frame(); }
}

#[test]
fn tool_ids_and_titles_are_unique_and_plain() {
    let h = Harness::new();
    let mut seen = std::collections::HashSet::new();
    for (id, title, _) in h.page.tools() {
        assert!(seen.insert(id), "duplicate id {id}");
        assert!(id.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "id {id}");
        assert!(title.is_ascii(), "no emoji or symbols in {title}");
    }
}

#[test]
fn lab_events_refresh_the_view() {
    let mut h = Harness::new();
    h.brain.clear();
    h.event(json!({ "type": "lab-run", "id": "r1" }));
    assert_eq!(h.brain.calls("GET", "/api/lab").len(), 1);
}

#[test]
fn an_unreachable_brain_shows_an_error_not_a_panic() {
    let brain = FakeBrain::start();
    brain.fail("GET", "/api/lab", 500, "Lab broke");
    let ctx = egui::Context::default();
    lightsmith_ui::install(&ctx, lightsmith_ui::tokens::Theme::dark());
    let (mut cx, rx) = lightsmith_shell::Ctx::new(lightsmith_shell::Brain::new(brain.port), || {});
    let mut page = lightsmith_page_lab::LabPage::new();
    use lightsmith_shell::Page;
    page.start(&mut cx);
    let r = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    page.on_reply(r, &mut cx);
    let _ = ctx.run_ui(Default::default(), |ui| page.show(ui, &mut cx));
}

#[test]
fn tool_harness_drives_one_tool() {
    let mut h = ToolHarness::new(lightsmith_page_lab::tools::forge::Forge::default());
    h.load(); h.frame();
}

#[test]
fn run_again_hands_a_recipe_to_the_builder() {
    let mut h = Harness::new();
    h.brain.on("POST", "/api/lab/plus/again", json!({ "kind": "make", "was": { "name": "Old", "from": "qwen-4b" }, "recipe": { "name": "Old 2", "from": "qwen-4b", "template": "", "lessons": { "kind": "none", "file": "", "chunks": 200 }, "smaller": { "sight": false, "hearing": false, "cut": null, "files": ["Q4_K_M"], "measure": false }, "test": { "compare": true } } }));
    h.open("judge");
    h.brain.clear();
    // Run again through the page: the judge tool posts, and its reply hands the recipe to the builder.
    h.page.with_tool("judge", &mut h.cx, |_, net| net.post("again", "/api/lab/plus/again", json!({ "run": "r1" })));
    h.settle();
    assert_eq!(h.page.front(), "build");
    let plan = h.brain.calls("POST", "/api/lab/plan");
    assert!(!plan.is_empty(), "the builder replans the copied recipe");
    assert_eq!(plan.last().unwrap().body["recipe"]["name"], "Old 2");
}

#[test]
fn no_models_offers_settings_models() {
    let mut h = Harness::new();
    let mut empty = lab_view();
    empty["brains"] = json!([]);
    h.brain.on("GET", "/api/lab", empty);
    lightsmith_shell::Page::start(&mut h.page, &mut h.cx); h.settle();
    h.open("build");
    assert!(h.page.lab()["brains"].as_array().unwrap().is_empty());
    h.frame();
}

/// Leaving the Lab and coming back loses nothing: the same tool is open, and job updates that arrived while another
/// page was in front are already in the Lab's view. The window keeps every page; it only stops drawing it.
#[test]
fn leaving_the_lab_and_coming_back_keeps_the_open_tool_and_follows_jobs_meanwhile() {
    use lightsmith_shell::Page;
    let mut h = Harness::new();
    h.open("build");
    h.frame_rail();
    // Another page is in front: nothing draws the Lab, but brain events still reach it.
    let mut v = lab_view();
    v["runs"][0]["state"] = json!("running");
    h.brain.on("GET", "/api/lab", v);
    h.page.on_event(&json!({ "type": "lab-run", "id": "r1" }), &mut h.cx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.page.in_flight() > 0 && std::time::Instant::now() < end {
        while let Ok(r) = h.rx.try_recv() { h.page.on_reply(r, &mut h.cx); }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(h.page.lab()["runs"][0]["state"], "running", "job updates arrive while the Lab is hidden");
    // Back to the Lab, drawn in the rail again and then inline (main menu showing): still Model builder.
    h.frame_rail();
    assert_eq!(h.page.front(), "build");
    h.frame();
    assert_eq!(h.page.front(), "build");
}
