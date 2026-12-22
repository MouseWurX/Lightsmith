//! The Routines page against a fake brain that answers with the real brain's recorded routines: the list, opening
//! one, editing on the canvas with the pointer, save, approve, switch, run, versions, delete, and n8n import.
mod support;
use egui::{Event, PointerButton, Pos2, Vec2};
use lightsmith_page_tools::graph;
use lightsmith_page_tools::routines::{Pin, Sel};
use lightsmith_page_tools::RoutinesPage;
use lightsmith_ui::widgets::Status;
use serde_json::{json, Value};
use support::*;

const DAILY_RUN: &str = "aaaaaaaa-1111-4111-8111-111111111111";

fn g(key: &str) -> Value { golden("routines", key) }

fn page() -> Harness<RoutinesPage> {
    let brain = FakeBrain::start();
    brain.on("GET", "/api/routines", g("GET /api/routines"));
    for id in ["broken", "daily", "ugly"] {
        brain.on("GET", &format!("/api/routines?id={id}"), g(&format!("GET /api/routines?id={id}")));
    }
    brain.on("GET", &format!("/api/routines?id=daily&run={DAILY_RUN}"), g(&format!("GET /api/routines?id=daily&run={DAILY_RUN}")));
    let mut h = Harness::new(RoutinesPage::new(), brain);
    h.frame();
    h.settle();
    h
}

fn open_daily(h: &mut Harness<RoutinesPage>) {
    h.with(|p, cx| p.open(cx, "daily"));
    h.frame();
    h.frame();
    assert_eq!(graph::id(h.page.current.as_ref().unwrap()), "daily");
}

fn press(h: &mut Harness<RoutinesPage>, from: Pos2, to: Pos2) {
    let m = egui::Modifiers::default();
    h.input.push(Event::PointerMoved(from));
    h.frame();
    h.input.push(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: m });
    h.frame();
    for i in 1..=6 {
        h.input.push(Event::PointerMoved(from + (to - from) * (i as f32 / 6.0)));
        h.frame();
    }
    h.input.push(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: m });
    h.frame();
    h.frame();
}

#[test]
fn opening_the_page_lists_routines_and_opens_the_first() {
    let mut h = page();
    assert_eq!(h.page.all["list"].as_array().unwrap().len(), 5);
    assert!(!h.page.tables.is_empty());
    assert_eq!(graph::id(h.page.current.as_ref().unwrap()), "broken");
    assert!(!h.page.dirty());
    open_daily(&mut h);
    assert_eq!(h.page.server["routine"]["hash"], "1f00e60bea");
    // Every box kind draws, with the problems of the broken one and the ugly one.
    for id in ["broken", "ugly"] {
        h.with(|p, cx| p.open(cx, id));
        h.frame();
    }
}

#[test]
fn a_run_draws_on_the_grid_and_its_steps_show_in_the_inspector() {
    let mut h = page();
    open_daily(&mut h);
    h.with(|p, cx| p.show_run(cx, DAILY_RUN));
    assert_eq!(h.page.run.as_ref().unwrap()["status"], "done");
    h.page.sel = Some(Sel::Node("n1".into()));
    h.frame();
}

#[test]
fn dragging_a_box_moves_it_and_undo_puts_it_back() {
    let mut h = page();
    open_daily(&mut h);
    let n2 = graph::node(h.page.current.as_ref().unwrap(), "n2").unwrap().clone();
    let (x, y) = graph::pos(&n2);
    let at = h.page.to_screen(Pos2::new(x + 100.0, y + 60.0));
    let z = h.page.zoom;
    press(&mut h, at, at + Vec2::new(200.0, 0.0) * z);
    let (nx, ny) = graph::pos(graph::node(h.page.current.as_ref().unwrap(), "n2").unwrap());
    assert!((nx - (x + 200.0)).abs() <= 10.0 && ny == y, "moved to {nx},{ny} from {x},{y}");
    assert!(h.page.dirty());
    assert_eq!(h.page.sel, Some(Sel::Node("n2".into())));
    h.page.undo();
    assert_eq!(graph::pos(graph::node(h.page.current.as_ref().unwrap(), "n2").unwrap()), (x, y));
    assert!(!h.page.dirty());
}

#[test]
fn a_then_wire_dropped_on_empty_grid_offers_a_step_and_wires_it_in() {
    let mut h = page();
    open_daily(&mut h);
    let from = h.page.pin_on_screen("n3", "then").expect("n3 has a then pin");
    let to = from + Vec2::new(30.0, 260.0);
    press(&mut h, from, to);
    let (at, after) = h.page.add_at.clone().expect("the add menu opened");
    assert_eq!(after, Some(("n3".to_string(), "then".to_string())));
    h.page.add_at = None;
    h.page.add("wait", None, at, after);
    let r = h.page.current.clone().unwrap();
    assert!(graph::wires(&r).iter().any(|w| w["from"] == "n3" && w["to"] == "n5"));
    assert_eq!(h.page.sel, Some(Sel::Node("n5".into())));
    h.frame();
}

#[test]
fn a_then_wire_dragged_onto_a_box_joins_them() {
    let mut h = page();
    open_daily(&mut h);
    h.page.change(|_, r| graph::unwire_exec(r, "n1", "then"));
    let from = h.page.pin_on_screen("n1", "then").unwrap();
    let to = h.page.pin_on_screen("n3", "in").unwrap();
    press(&mut h, from, to);
    let r = h.page.current.clone().unwrap();
    assert!(graph::wires(&r).iter().any(|w| w["from"] == "n1" && w["out"] == "then" && w["to"] == "n3"), "{:?}", graph::wires(&r));
}

#[test]
fn pins_of_the_wrong_colour_do_not_join() {
    let mut h = page();
    open_daily(&mut h);
    h.page.connect(&Pin::Out("n2".into(), "text".into(), "text".into()), &Pin::Field("n3".into(), "add".into(), "yesno".into()));
    assert_eq!(h.page.note.as_ref().unwrap().0, Status::Warn);
    assert!(!h.page.dirty());
    h.page.connect(&Pin::Field("n3".into(), "name".into(), "text".into()), &Pin::Out("n2".into(), "text".into(), "text".into()));
    assert_eq!(graph::field_str(graph::node(h.page.current.as_ref().unwrap(), "n3").unwrap(), "name"), "{{n2.text}}");
}

#[test]
fn save_sends_the_routine_only_and_approve_sends_the_saved_hash() {
    let mut h = page();
    open_daily(&mut h);
    h.page.add("wait", None, Pos2::new(700.0, 120.0), Some(("n3".into(), "then".into())));
    assert!(h.page.dirty());
    let mut saved = g("GET /api/routines");
    let mut routine = g("GET /api/routines?id=daily")["routine"].clone();
    routine["changedSinceOk"] = json!(true);
    routine["hash"] = json!("newhash");
    saved["routine"] = routine.clone();
    h.brain.on("POST", "/api/routines", saved);
    let mut after = g("GET /api/routines?id=daily");
    after["routine"] = routine;
    h.brain.on("GET", "/api/routines?id=daily", after);
    h.with(|p, cx| p.save(cx));
    let body = h.brain.last_body("POST", "/api/routines");
    let sent = &body["save"];
    assert!(sent.get("hash").is_none() && sent.get("problems").is_none(), "only the routine is sent");
    assert_eq!(graph::nodes(sent).len(), 5);
    assert!(!h.page.dirty());
    assert!(h.page.note.as_ref().unwrap().1.contains("needs your approval again"));
    h.with(|p, cx| p.approve(cx));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "approve": "daily", "hash": "newhash" }));
}

#[test]
fn switch_run_test_stop_rollback_and_delete_send_bobs_bodies() {
    let mut h = page();
    open_daily(&mut h);
    h.brain.on("POST", "/api/routines", g("POST /api/routines {\"id\":\"daily\",\"on\":false}"));
    h.with(|p, cx| p.set_on(cx, false));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "id": "daily", "on": false }));
    assert_eq!(h.page.note.as_ref().unwrap().1, "Switched off.");
    h.brain.fail("POST", "/api/routines", 501, "Running a routine is not available yet.");
    h.with(|p, cx| p.run_now(cx, false));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "runNow": "daily" }));
    assert_eq!(h.page.note.clone().unwrap(), (Status::Bad, "Running a routine is not available yet.".to_string()));
    h.with(|p, cx| p.run_now(cx, true));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "test": "daily" }));
    h.brain.on("POST", "/api/routines", json!({ "stopped": false }));
    h.with(|p, cx| p.stop(cx));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "stop": "daily" }));
    h.brain.on("POST", "/api/routines", g("POST /api/routines {\"rollback\":\"daily\",\"version\":2}"));
    h.with(|p, cx| p.rollback(cx, 1));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "rollback": "daily", "version": 1 }));
    assert_eq!(graph::id(h.page.current.as_ref().unwrap()), "daily");
    h.brain.on("POST", "/api/routines", g("GET /api/routines"));
    h.with(|p, cx| p.remove(cx));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "remove": "daily" }));
    assert_eq!(graph::id(h.page.current.as_ref().unwrap()), "broken", "the first routine opens after a delete");
}

#[test]
fn importing_an_n8n_workflow_sends_it_and_shows_the_report() {
    let mut h = page();
    let wf = r#"{"nodes":[{"name":"Schedule","type":"n8n-nodes-base.scheduleTrigger","parameters":{}}],"connections":{}}"#;
    let mut ans = g("GET /api/routines");
    ans["routine"] = g("GET /api/routines?id=daily")["routine"].clone();
    ans["report"] = json!({ "name": "Imported", "lines": ["2 of 3 steps became boxes."], "starts": ["Schedule", "Webhook"], "start": "Schedule",
        "todo": [{ "step": "Code", "text": "Code steps can't run here." }], "changed": [], "dropped": [] });
    h.brain.on("POST", "/api/routines", ans);
    h.page.import_open = true;
    h.with(|p, cx| p.import(cx));
    assert!(h.brain.calls("POST", "/api/routines").is_empty(), "nothing to import yet");
    h.page.import_text = wf.into();
    h.with(|p, cx| p.import(cx));
    assert_eq!(h.brain.last_body("POST", "/api/routines"), json!({ "bringIn": wf, "start": "" }));
    let im = h.page.imported.as_ref().expect("the report shows");
    assert_eq!(im.report["todo"][0]["step"], "Code");
    assert_eq!(h.page.import_start, "Schedule");
    h.frame();
    // Picking the other start imports the same text again, after taking the first import away.
    h.page.import_start = "Webhook".into();
    h.brain.clear();
    h.with(|p, cx| p.import(cx));
    let posts = h.brain.calls("POST", "/api/routines");
    assert_eq!(posts[0].body, json!({ "remove": "daily" }));
    assert_eq!(posts[1].body, json!({ "bringIn": wf, "start": "Webhook" }));
    assert!(graph::looks_like_n8n(wf));
}

#[test]
fn deleting_a_selected_box_by_key_and_copying_it() {
    let mut h = page();
    open_daily(&mut h);
    h.page.sel = Some(Sel::Node("n2".into()));
    h.page.duplicate_selected();
    assert_eq!(h.page.sel, Some(Sel::Node("n5".into())));
    h.page.remove_selected();
    h.page.sel = Some(Sel::Exec { from: "n1".into(), out: "then".into() });
    h.page.remove_selected();
    let r = h.page.current.clone().unwrap();
    assert!(graph::node(&r, "n5").is_none());
    assert!(!graph::wires(&r).iter().any(|w| w["from"] == "n1"));
    h.page.undo();
    h.page.undo();
    h.page.redo();
    h.frame();
}

#[test]
fn a_failed_list_offers_try_again() {
    let brain = FakeBrain::start();
    brain.fail("GET", "/api/routines", 500, "Routines failed.");
    let mut h = Harness::new(RoutinesPage::new(), brain);
    h.frame();
    h.settle();
    assert_eq!(h.page.load_error.as_deref(), Some("Routines failed."));
}
