//! The Tools page against a fake brain that answers with the real brain's recorded views: what it loads, what each
//! action sends, and every section drawn without a panic.
mod support;
use lightsmith_page_tools::tools::Section;
use lightsmith_page_tools::ToolsPage;
use lightsmith_shell::Page;
use lightsmith_ui::widgets::Status;
use serde_json::{json, Value};
use support::*;

fn hands() -> Value { golden("hands", "GET /api/hands") }

fn schedules() -> Value {
    json!({ "on": true, "platform": "win32", "windowsTask": false, "next": null, "list": [
        { "id": "s1", "name": "Tidy Downloads", "says": "every Monday at 09:00", "enabled": true, "nextDue": 4_000_000_000_000u64, "lastResult": { "ok": true }, "job": { "task": "Tidy my Downloads folder" } },
        { "id": "s2", "name": "Back up notes", "says": "daily at 18:00", "enabled": false, "job": { "task": "Copy notes" } } ] })
}

fn page() -> Harness<ToolsPage> {
    let brain = FakeBrain::start();
    brain.on("GET", "/api/hands", hands()).on("GET", "/api/hands/schedules", schedules());
    let mut h = Harness::new(ToolsPage::new(), brain);
    h.frame();
    h.settle();
    h
}

#[test]
fn opening_the_page_reads_tools_and_schedules_and_draws_every_section() {
    let mut h = page();
    assert_eq!(h.brain.calls("GET", "/api/hands").len(), 1);
    assert_eq!(h.brain.calls("GET", "/api/hands/schedules").len(), 1);
    assert!(h.page.view["settings"].is_object());
    for s in Section::ALL {
        h.page.section = s;
        h.frame();
        h.frame();
    }
}

#[test]
fn adding_a_folder_sends_the_whole_list_and_says_when_it_is_not_a_folder() {
    let mut h = page();
    let before: Vec<Value> = h.page.view["settings"]["folders"].as_array().unwrap().clone();
    h.page.new_folder = "  \"/tmp/fake/new\"  ".into();
    let mut refused = hands();
    refused["refused"] = json!(["/tmp/fake/new"]);
    h.brain.on("POST", "/api/hands/settings", refused);
    h.with(|p, cx| p.add_folder(cx));
    let sent = h.brain.last_body("POST", "/api/hands/settings")["folders"].as_array().unwrap().clone();
    assert_eq!(sent.len(), before.len() + 1);
    assert_eq!(sent.last().unwrap(), "/tmp/fake/new");
    let (s, words) = h.page.note.clone().unwrap();
    assert_eq!(s, Status::Bad);
    assert!(words.contains("Not a folder on this computer"), "{words}");
    // The typed path stays so it can be fixed.
    assert!(!h.page.new_folder.is_empty());
}

#[test]
fn a_folder_already_allowed_is_not_sent_again() {
    let mut h = page();
    let first = h.page.view["settings"]["folders"][0].as_str().unwrap().to_string();
    h.page.new_folder = first;
    h.with(|p, cx| p.add_folder(cx));
    assert!(h.brain.calls("POST", "/api/hands/settings").is_empty());
    assert_eq!(h.page.note.as_ref().unwrap().0, Status::Warn);
}

#[test]
fn saving_a_command_sends_bobs_recipe_shape() {
    let mut h = page();
    h.with(|p, cx| p.save_command(cx));
    assert!(h.brain.calls("POST", "/api/hands/recipes").is_empty(), "nothing is sent without a name and program");
    h.page.command.name = "Build".into();
    h.page.command.program = "cargo".into();
    h.page.command.args = "build\n\n--release\n".into();
    h.page.command.folder = "'/tmp/fake/app'".into();
    h.brain.on("POST", "/api/hands/recipes", json!({ "recipes": [] }));
    h.with(|p, cx| p.save_command(cx));
    assert_eq!(h.brain.last_body("POST", "/api/hands/recipes"), json!({ "save": { "name": "Build", "cmd": "cargo", "args": ["build", "--release"], "cwd": "/tmp/fake/app" } }));
    assert!(h.page.command.name.is_empty(), "the form clears after saving");
    assert_eq!(h.page.note.as_ref().unwrap().1, "Command saved.");
}

#[test]
fn run_stop_and_undo_send_their_ids() {
    let mut h = page();
    h.with(|p, cx| p.run_command(cx, "Build"));
    assert_eq!(h.brain.last_body("POST", "/api/hands/run-recipe"), json!({ "name": "Build" }));
    h.with(|p, cx| p.stop_run(cx, "r9"));
    assert_eq!(h.brain.last_body("POST", "/api/hands/stop"), json!({ "runId": "r9" }));
    let mut undone = hands();
    undone["done"] = json!(["a"]);
    undone["manual"] = json!(["b"]);
    undone["failed"] = json!([]);
    h.brain.on("POST", "/api/hands/undo", undone);
    h.with(|p, cx| p.undo(cx, "odd-steps"));
    assert_eq!(h.brain.last_body("POST", "/api/hands/undo"), json!({ "id": "odd-steps" }));
    assert_eq!(h.page.note.as_ref().unwrap().1, "File job undone. 1 item went to the Recycle Bin; restore it from there.");
    assert!(h.page.view.get("done").is_none(), "the view keeps only the tools view");
}

#[test]
fn custom_tools_and_packs_switch_show_code_and_remove() {
    let mut h = page();
    h.brain.on("POST", "/api/hands/mytools", json!({ "name": "x", "code": "export default 1" }));
    h.with(|p, cx| p.toggle_tool_code(cx, "x"));
    assert_eq!(h.brain.last_body("POST", "/api/hands/mytools"), json!({ "name": "x", "code": true }));
    assert_eq!(h.page.code.get("tool:x").map(String::as_str), Some("export default 1"));
    h.page.section = Section::CustomTools;
    h.frame();
    // Pressed again, the code hides with no call.
    h.with(|p, cx| p.toggle_tool_code(cx, "x"));
    assert_eq!(h.brain.calls("POST", "/api/hands/mytools").len(), 1);
    h.brain.on("POST", "/api/hands/mytools", hands());
    h.with(|p, cx| p.set_tool(cx, "x", false));
    assert_eq!(h.brain.last_body("POST", "/api/hands/mytools"), json!({ "name": "x", "on": false }));
    h.brain.on("POST", "/api/hands/packs", json!({ "note": "That pack can't be added.", "problems": ["No manifest.json"], "settings": {} }));
    h.page.pack_path = "/tmp/fake/pack.zip".into();
    h.with(|p, cx| p.add_pack(cx));
    assert_eq!(h.brain.last_body("POST", "/api/hands/packs"), json!({ "add": "/tmp/fake/pack.zip" }));
    assert_eq!(h.page.pack_problems, vec!["No manifest.json".to_string()]);
    h.frame();
}

#[test]
fn blender_is_set_up_with_one_button_and_one_choice() {
    let mut h = page();
    h.brain.on("POST", "/api/hands/mcp", hands());
    h.with(|p, cx| p.install_blender(cx));
    assert_eq!(h.brain.last_body("POST", "/api/hands/mcp"), json!({ "blenderLink": true }));
    h.with(|p, cx| p.set_way3d(cx, "mesh"));
    assert_eq!(h.brain.last_body("POST", "/api/hands/mcp"), json!({ "way3d": "mesh" }));
    h.frame();
}

#[test]
fn an_mcp_server_needs_a_program_or_an_address_not_both() {
    let mut h = page();
    h.page.mcp.name = "Blender".into();
    h.page.mcp.program = "uvx".into();
    h.page.mcp.url = "http://127.0.0.1:9/mcp".into();
    h.with(|p, cx| p.add_mcp(cx));
    assert!(h.brain.calls("POST", "/api/hands/mcp").is_empty());
    assert!(h.page.note.as_ref().unwrap().1.contains("not both"));
    h.page.use_preset("unreal");
    assert!(h.page.mcp.program.is_empty() && h.page.mcp.args.is_empty());
    assert_eq!(h.page.mcp.url, "http://127.0.0.1:8000/mcp");
    let mut added = hands();
    added["note"] = json!("Added Unreal Engine, switched off.");
    h.brain.on("POST", "/api/hands/mcp", added);
    h.with(|p, cx| p.add_mcp(cx));
    assert_eq!(h.brain.last_body("POST", "/api/hands/mcp"), json!({ "add": { "name": "Unreal Engine", "cmd": "", "args": [], "url": "http://127.0.0.1:8000/mcp" } }));
    assert!(h.page.mcp.name.is_empty());
    h.with(|p, cx| p.check_mcp(cx, "unreal"));
    assert_eq!(h.brain.last_body("POST", "/api/hands/mcp"), json!({ "id": "unreal", "check": true }));
    // The recorded Unreal server carries an error, so the check reads as failed.
    assert_eq!(h.page.note.as_ref().unwrap().0, Status::Bad);
}

#[test]
fn schedules_switch_and_remove() {
    let mut h = page();
    h.page.section = Section::Schedules;
    h.frame();
    let mut after = schedules();
    after["list"][1]["enabled"] = json!(true);
    h.brain.on("POST", "/api/hands/schedules", after);
    h.with(|p, cx| p.set_schedule(cx, "s2", true));
    assert_eq!(h.brain.last_body("POST", "/api/hands/schedules"), json!({ "id": "s2", "on": true }));
    assert_eq!(h.page.sched["list"][1]["enabled"], true);
    h.with(|p, cx| p.remove_schedule(cx, "s1"));
    assert_eq!(h.brain.last_body("POST", "/api/hands/schedules"), json!({ "remove": "s1" }));
    h.with(|p, cx| p.set_wake_task(cx, true));
    assert_eq!(h.brain.last_body("POST", "/api/hands/schedules"), json!({ "windowsTask": true }));
}

#[test]
fn stop_all_and_resume() {
    let mut h = page();
    let mut stopped = hands();
    stopped["stopped"] = json!(2);
    h.brain.on("POST", "/api/hands/stop-all", stopped);
    h.with(|p, cx| p.stop_all(cx));
    assert_eq!(h.brain.calls("POST", "/api/hands/stop-all").len(), 1);
    assert!(h.page.note.as_ref().unwrap().1.starts_with("Stopped 2 tasks."));
    h.with(|p, cx| p.resume(cx));
    assert_eq!(h.brain.last_body("POST", "/api/hands/hold"), json!({ "held": false }));
}

#[test]
fn a_brain_error_is_shown_and_a_failed_load_offers_try_again() {
    let brain = FakeBrain::start();
    brain.fail("GET", "/api/hands", 500, "Hands view failed.");
    let mut h = Harness::new(ToolsPage::new(), brain);
    h.frame();
    h.settle();
    assert_eq!(h.page.load_error.as_deref(), Some("Hands view failed."));
    h.brain.on("GET", "/api/hands", hands());
    h.brain.fail("POST", "/api/hands/recipes", 400, "That name is taken.");
    h.with(|p, cx| p.load(cx));
    assert!(h.page.load_error.is_none());
    h.with(|p, cx| p.remove_command(cx, "Build"));
    assert_eq!(h.page.note.clone().unwrap(), (Status::Bad, "That name is taken.".to_string()));
}

#[test]
fn settings_events_read_the_view_again_once_the_page_was_opened() {
    let brain = FakeBrain::start();
    brain.on("GET", "/api/hands", hands());
    let mut h = Harness::new(ToolsPage::new(), brain);
    h.page.on_event(&json!({ "type": "hands" }), &mut h.cx);
    assert_eq!(h.page.in_flight(), 0, "a page never opened makes no calls");
    h.frame();
    h.settle();
    h.brain.clear();
    h.page.on_event(&json!({ "type": "run-end" }), &mut h.cx);
    h.settle();
    assert_eq!(h.brain.calls("GET", "/api/hands").len(), 1);
}
