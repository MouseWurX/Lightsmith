// Tests on a fake brain: the wiring is driven with answers shaped like the Node brain's, and the HTTP client talks to
// a small fake server on 127.0.0.1. Nothing reads the real computer.
use super::*;
use lightsmith_ui::screens::truthy;

fn wiring() -> Wiring { Wiring::new(routes::shipped(), catalog(), LocalPrefs::open(None)) }

#[test]
fn every_setting_has_a_place_to_read_and_save_or_is_an_action_or_kept_locally() {
    let w = wiring();
    let mut kinds = (0, 0, 0);
    for k in &w.keys {
        let r = w.route(k);
        if r.local { kinds.1 += 1; continue; }
        if r.action.is_some() || w.rows[k]["type"] == "action" { kinds.2 += 1; continue; }
        assert!(r.get.starts_with("/api/") && r.post.starts_with("/api/"), "{}: {:?}", k, r);
        kinds.0 += 1;
    }
    assert_eq!(w.keys.len(), 410, "no setting is dropped by mistake (Remember what it looks up and Looked-up pages added Dec 23; Check in now, People, Passcode reset, Files between devices, gameSwitch, the three company status icon switches became one Chat heads row, labCouncil, the six account and bot panels, the word list download added Dec 22; the three Instant file search rows, cloudBrains, skills, knowledgeLookup, Serverless cloud GPUs, the knowledge library, Search by meaning and labChat added Dec 7; seven Bob flavour settings moved to internal Dec 8; Pair a computer, Mesh status and Review on another computer added Dec 22)");
    assert!(kinds.0 > 340 && kinds.1 == 4, "{:?}", kinds);
    assert!(w.start().contains(&Call::Get { route: "/api/settings".into() }));
}

#[test]
fn a_change_is_saved_then_read_back() {
    let mut w = wiring();
    w.on_get("/api/settings", json!({ "planFirst": false, "updates": { "autoCheck": false } }));
    assert_eq!(w.screen.values["planFirst"], json!(false));
    w.screen.set("planFirst", json!(true));
    let calls = w.drain();
    assert_eq!(calls, vec![Call::Save { key: "planFirst".into(), route: "/api/settings".into(), body: json!({ "planFirst": true }), privacy_ok: String::new() }]);
    let back = w.on_saved("planFirst", json!(true), Ok((200, json!({ "planFirst": true }))));
    assert_eq!(back, vec![Call::Get { route: "/api/settings".into() }]);
    w.on_get("/api/settings", json!({ "planFirst": true }));
    assert_eq!(w.screen.notes["planFirst"].0, Status::Ok);
    // The brain refuses: the read-back puts the old value back and says so.
    w.screen.set("planFirst", json!(false));
    w.drain();
    w.on_saved("planFirst", json!(false), Ok((200, json!({}))));
    w.on_get("/api/settings", json!({ "planFirst": true }));
    assert_eq!(w.screen.values["planFirst"], json!(true));
    assert_eq!(w.screen.notes["planFirst"].0, Status::Warn);
}

#[test]
fn a_switch_works_on_the_first_try_while_older_reads_are_still_answering() {
    // Bob's Dec 6 real-app check: options did not turn on at the first click. Here: a read sent before the save landed
    // (the page's first reads, or another switch's read-back) answered with the old value, flipped the switch back
    // and said "Not saved".
    let mut w = wiring();
    let first = w.get_sent(); // the page's first read, still on its way
    w.screen.set("planFirst", json!(true));
    w.screen.set("chatRedo", json!(false));
    assert_eq!(w.drain().len(), 2);
    w.on_get_at("/api/settings", first, json!({ "planFirst": false, "chatRedo": true }));
    assert_eq!((w.screen.values["planFirst"].clone(), w.screen.values["chatRedo"].clone()), (json!(true), json!(false)), "a save under way keeps what you set");
    assert_eq!(w.screen.notes["planFirst"].0, Status::Busy);
    // planFirst's save lands; its read-back goes out. chatRedo's save is still under way.
    w.on_saved("planFirst", json!(true), Ok((200, json!({ "planFirst": true }))));
    let back = w.get_sent();
    // A read sent before planFirst landed answers late: still not the one that counts.
    w.on_get_at("/api/settings", first, json!({ "planFirst": false, "chatRedo": true }));
    assert_eq!(w.screen.values["planFirst"], json!(true));
    w.on_get_at("/api/settings", back, json!({ "planFirst": true, "chatRedo": true }));
    assert_eq!(w.screen.notes["planFirst"], (Status::Ok, "Saved.".into()));
    assert_eq!(w.screen.values["chatRedo"], json!(false), "chatRedo's save hasn't landed: its switch stays where you put it");
    w.on_saved("chatRedo", json!(false), Ok((200, json!({}))));
    let back2 = w.get_sent();
    w.on_get_at("/api/settings", back2, json!({ "planFirst": true, "chatRedo": false }));
    assert_eq!(w.screen.notes["chatRedo"], (Status::Ok, "Saved.".into()));
    assert!(w.hold.is_empty());
    // A refusal still shows: the read after the save puts the brain's value back.
    w.screen.set("planFirst", json!(false));
    w.drain();
    w.on_saved("planFirst", json!(false), Ok((200, json!({}))));
    let back3 = w.get_sent();
    w.on_get_at("/api/settings", back3, json!({ "planFirst": true }));
    assert_eq!((w.screen.values["planFirst"].clone(), w.screen.notes["planFirst"].0), (json!(true), Status::Warn));
}

#[test]
fn a_switch_waiting_on_its_privacy_card_stays_on_until_answered() {
    let mut w = wiring();
    w.screen.set("webSearch", json!(true));
    w.drain();
    w.on_saved("webSearch", json!(true), Ok((428, json!({ "privacy": [{ "id": "web-search" }] }))));
    w.on_get("/api/settings", json!({ "webSearch": false }));
    assert_eq!(w.screen.values["webSearch"], json!(true), "another read doesn't turn it off under the card");
    w.privacy_done(false);
    w.on_get_at("/api/settings", w.sent + 1, json!({ "webSearch": false }));
    assert_eq!(w.screen.values["webSearch"], json!(false), "Cancel reads the real value back");
}

#[test]
fn settings_on_other_routes_use_their_own_body() {
    let mut w = wiring();
    w.on_get("/api/harness", json!({ "quietHours": { "on": false, "from": "23:00", "to": "06:30" } }));
    w.screen.set("quietHours.on", json!(true));
    match &w.drain()[0] {
        Call::Save { route, body, .. } => {
            assert_eq!(route, "/api/harness");
            assert_eq!(body["patch"]["quietHours"], json!({ "on": true, "from": "23:00", "to": "06:30" }), "the rest of the object is kept");
        }
        c => panic!("{:?}", c),
    }
}

#[test]
fn turning_on_web_search_shows_the_privacy_card_first() {
    let mut w = wiring();
    w.screen.set("webSearch", json!(true));
    w.drain();
    let card = json!({ "id": "web-search", "name": "Web search", "sends": "Your search words", "to": "The search service", "sees": "It sees your searches" });
    assert!(w.on_saved("webSearch", json!(true), Ok((428, json!({ "error": "Confirm it", "privacy": [card] })))).is_empty());
    assert!(w.privacy.is_some());
    let calls = w.privacy_done(true);
    assert!(matches!(&calls[0], Call::Save { privacy_ok, body, .. } if privacy_ok == "web-search" && body == &json!({ "webSearch": true })));
    w.screen.set("webSearch", json!(true));
    w.on_saved("webSearch", json!(true), Ok((428, json!({ "privacy": [{ "id": "web-search" }] }))));
    assert_eq!(w.privacy_done(false), vec![Call::Get { route: "/api/settings".into() }]);
}

#[test]
fn settings_bob_kept_in_the_browser_are_kept_in_a_prefs_file() {
    let dir = std::env::temp_dir().join(format!("lightsmith-prefs-{}", std::process::id()));
    let file = dir.join("prefs.json");
    let mut w = Wiring::new(routes::shipped(), catalog(), LocalPrefs::open(Some(file.clone())));
    w.screen.set("bob-speak", json!(true));
    assert!(w.drain().is_empty(), "nothing goes to the brain");
    let again = Wiring::new(routes::shipped(), catalog(), LocalPrefs::open(Some(file)));
    assert_eq!(again.screen.values["bob-speak"], json!(true));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_merged_row_sets_every_key_it_stands_for() {
    let mut w = wiring();
    let m = w.screen.catalog.iter().find(|r| r["key"] == "merge:updates").cloned().unwrap();
    let off = m["options"].as_array().unwrap().iter().position(|o| o["label"] == "Off").unwrap();
    w.screen.merge_choose(&m, off);
    let keys: Vec<String> = w.drain().into_iter().filter_map(|c| match c { Call::Save { key, .. } => Some(key), _ => None }).collect();
    assert_eq!(keys, vec!["catalogUpdates".to_string(), "engineUpdates.auto".to_string()], "the keys already off are not sent again");
    let fresh = wiring();
    assert_eq!(fresh.screen.merge_pick(&m).map(|i| m["options"][i]["label"].as_str().unwrap().to_string()).as_deref(), Some("Models and engine only"), "the defaults match an option");
    assert_eq!(w.screen.merge_pick(&m), Some(off));
}

#[test]
fn about_55_switches_show_on_a_fresh_profile_and_every_other_setting_is_still_reachable() {
    let mut w = wiring();
    let mut shown = 0;
    for (id, _, _) in lightsmith_ui::screens::SECTIONS {
        w.screen.section = id.into();
        shown += w.screen.visible().iter().filter(|r| r["type"] == "switch" && !r["advanced"].as_bool().unwrap_or(false)).count();
    }
    assert!((50..=59).contains(&shown), "{} switches show", shown);
    // Every setting is found by search under its new or old name.
    for r in w.screen.catalog.clone().iter().filter(|r| r["type"] != "merge") {
        w.screen.query = r["label"].as_str().unwrap().to_string();
        assert!(w.screen.visible().iter().any(|x| x["key"] == r["key"]), "{} can't be found", r["key"]);
    }
    // A row under a switch shows once that switch is on.
    w.screen.query.clear();
    w.screen.section = "tools".into();
    assert!(!w.screen.visible().iter().any(|r| r["key"] == "hands.files.on"));
    w.screen.load("hands.enabled", json!(true));
    assert!(w.screen.visible().iter().any(|r| r["key"] == "hands.files.on"));
    assert!(truthy(Some(&json!("x"))) && !truthy(Some(&json!(0))));
}

#[test]
fn actions_post_confirm_or_open_an_editor() {
    let mut w = wiring();
    assert!(matches!(&w.action("action.helpBundle")[0], Call::Post { route, .. } if route == "/api/help-bundle"));
    assert!(w.action("action.uninstall").is_empty(), "removing the app asks for a second press");
    assert!(matches!(&w.action("action.uninstall")[0], Call::Post { route, .. } if route == "/api/uninstall"));
    // A setting with no form yet opens as JSON, read and saved through its route.
    w.on_get("/api/settings", json!({ "engineTuning": { "threads": 8 } }));
    w.action("engineTuning");
    assert!(w.editor.as_ref().unwrap().text.contains("\"threads\": 8"));
    w.editor.as_mut().unwrap().text = "{ not json".into();
    assert!(w.editor_done(true).is_empty() && !w.editor.as_ref().unwrap().error.is_empty());
    w.editor.as_mut().unwrap().text = r#"{ "threads": 6 }"#.into();
    assert!(matches!(&w.editor_done(true)[0], Call::Save { body, .. } if body == &json!({ "engineTuning": { "threads": 6 } })));
    w.action("action.setup");
    assert!(w.run_setup);
}

#[test]
fn secrets_are_never_read_back_only_marked_saved() {
    let mut w = wiring();
    let r = w.route("email.password");
    let route = r.saved_route().unwrap();
    w.on_get(&route, json!({ "passwordSaved": true }));
    assert_eq!(w.screen.saved.get("email.password"), Some(&true));
    assert!(!w.screen.values.get("email.password").is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty())));
}

/// A one-request HTTP server: answers with `status` and `body`, and hands back the request it got.
fn fake_brain(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut buf = vec![0u8; 8192];
        let mut got = String::new();
        loop {
            let n = s.read(&mut buf).unwrap();
            got.push_str(&String::from_utf8_lossy(&buf[..n]));
            if n == 0 { break; }
            if let Some(i) = got.find("\r\n\r\n") {
                let len = got.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                if got.len() >= i + 4 + len { break; }
            }
        }
        write!(s, "HTTP/1.1 {} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", status, body.len(), body).unwrap();
        got
    });
    (base, h)
}

#[test]
fn the_client_passes_the_privacy_confirmation_and_reports_the_status() {
    let (base, h) = fake_brain(428, r#"{"privacy":[{"id":"web-search"}]}"#);
    let (st, v) = client::call(&base, "POST", "/api/settings", Some(&json!({ "webSearch": true })), "web-search").unwrap();
    let req = h.join().unwrap().to_lowercase();
    assert_eq!(st, 428);
    assert_eq!(v["privacy"][0]["id"], "web-search");
    assert!(req.contains("x-bob: 1") && req.contains("x-bob-privacy-ok: web-search") && req.replace([' ', '\n'], "").contains("\"websearch\":true"), "{}", req);
    let (base, h) = fake_brain(200, r#"{"ok":false,"why":"Pick a folder first."}"#);
    let (st, v) = client::call(&base, "GET", "/api/backup", None, "").unwrap();
    h.join().unwrap();
    assert_eq!(client::refusal(st, &v).as_deref(), Some("Pick a folder first."));
    assert!(client::call("http://127.0.0.1:9", "GET", "/x", None, "").is_err());
}

#[test]
fn the_model_catalog_and_model_roles_rows_open_the_models_page() {
    for k in ["activeModels", "sessionBrains"] {
        let mut w = wiring();
        assert!(w.action(k).is_empty(), "{k}: no call");
        assert!(w.editor.is_none(), "{k}: no JSON editor");
        assert_eq!(w.go_to, Some("models"), "{k}");
    }
}

#[test]
fn every_form_names_a_setting_the_catalog_has_and_a_known_field_kind() {
    let w = wiring();
    let kinds = ["heading", "color", "contrast", "duration", "switch", "slider", "text", "longtext", "number", "time", "choice", "lines", "picks", "tools", "list", "map"];
    fn walk(f: &Value, kinds: &[&str], key: &str) {
        let k = f["kind"].as_str().unwrap_or("");
        assert!(kinds.contains(&k), "{}: unknown field kind {:?}", key, k);
        for sub in f["item"].as_array().into_iter().flatten() { walk(sub, kinds, key); }
        if let Some(v) = f.get("value") { let mut v = v.clone(); v["kind"] = v.get("kind").cloned().unwrap_or(json!("text")); walk(&v, kinds, key); }
        // What you read (labels, help, choices) never says Bob; the brain's own field names may.
        let mut shown = f.clone();
        for k in ["path", "from", "keysFrom", "rowFrom", "item", "value"] { shown.as_object_mut().unwrap().remove(k); }
        assert!(!shown.to_string().to_lowercase().contains("bob"), "{}: the form says Bob", key);
    }
    for (key, spec) in w.forms["forms"].as_object().unwrap() {
        assert!(w.screen.catalog.iter().any(|r| r["key"] == json!(key)), "forms.json names {} which is not in the catalog", key);
        assert!(!spec["title"].as_str().unwrap_or("").is_empty(), "{} has no title", key);
        for f in spec["fields"].as_array().unwrap() { walk(f, &kinds, key); }
        if spec.get("post").is_some() { assert!(w.route(key).action.and_then(|a| a.get("post").cloned()).is_some(), "{} posts but its route has no action post", key); }
    }
}

#[test]
fn a_form_reads_fresh_edits_and_saves_through_the_route() {
    let mut w = wiring();
    let calls = w.action("houseStyle");
    assert!(calls.contains(&Call::Get { route: "/api/settings".into() }));
    assert!(w.editor.is_none());
    w.on_get("/api/settings", json!({ "houseStyle": { "music": { "style": "jazz" }, "images": { "style": "ink" } } }));
    let f = w.form.as_mut().unwrap();
    assert_eq!(f.value["music"]["style"], json!("jazz"));
    assert!(f.note.is_none(), "loading is over");
    f.value["music"]["style"] = json!("chiptune");
    f.outcome = Some(true);
    let calls = w.form_drain();
    assert!(matches!(&calls[0], Call::Post { tag, route, body } if tag == "form:houseStyle" && route == "/api/settings" && body["houseStyle"]["music"]["style"] == json!("chiptune") && body["houseStyle"]["images"]["style"] == json!("ink")));
    // Refused: the form stays open and says why.
    w.on_form("houseStyle", Ok((400, json!({ "error": "That did not work" }))));
    assert!(w.form.as_ref().unwrap().note.as_ref().unwrap().1.contains("That did not work"));
    // Kept: the form closes and the row says so.
    let again = w.on_form("houseStyle", Ok((200, json!({}))));
    assert!(w.form.is_none());
    assert_eq!(w.screen.notes["houseStyle"].1, "Saved.");
    assert_eq!(again, vec![Call::Get { route: "/api/settings".into() }]);
}

#[test]
fn an_add_form_lists_what_exists_removes_and_adds() {
    let mut w = wiring();
    w.action("share.borrow.bobs");
    w.on_get("/api/share-brains", json!({ "borrow": { "bobs": [{ "name": "Den", "address": "100.64.0.2:7777" }] } }));
    let f = w.form.as_mut().unwrap();
    assert_eq!(f.items.len(), 1);
    assert_eq!(f.value["name"], json!(""), "the add fields start empty");
    f.removals.push(f.items[0].clone());
    let calls = w.form_drain();
    assert_eq!(calls, vec![Call::Post { tag: "form:share.borrow.bobs".into(), route: "/api/share-brains".into(), body: json!({ "removeBob": "100.64.0.2:7777" }) }]);
    let f = w.form.as_mut().unwrap();
    f.value["name"] = json!("Office");
    f.value["address"] = json!("100.64.0.3:7777");
    f.outcome = Some(true);
    assert!(w.form_drain().is_empty(), "the passcode is required");
    assert_eq!(w.form.as_ref().unwrap().note.as_ref().unwrap().1, "Passcode is required.");
    let f = w.form.as_mut().unwrap();
    f.value["passcode"] = json!("abcdef");
    f.outcome = Some(true);
    let calls = w.form_drain();
    assert!(matches!(&calls[0], Call::Post { body, .. } if body == &json!({ "addBob": { "name": "Office", "address": "100.64.0.3:7777", "passcode": "abcdef" } })));
    w.on_form("share.borrow.bobs", Ok((200, json!({}))));
    let f = w.form.as_ref().unwrap();
    assert_eq!(f.value["name"], json!(""), "ready for the next one");
    assert_eq!(f.note.as_ref().unwrap().1, "Done.");
    // A coding agent is removed through its own route.
    w.form = None;
    w.action("codingAgents.agents");
    w.on_get("/api/coding-agents", json!({ "agents": [{ "id": "a1b2", "name": "Site", "folder": "/work" }], "kinds": [{ "id": "claude", "name": "Claude Code" }] }));
    let f = w.form.as_mut().unwrap();
    assert_eq!(f.choices(&f.spec["fields"][0].clone()), vec![(json!("claude"), "Claude Code".to_string())]);
    f.removals.push(f.items[0].clone());
    assert!(matches!(&w.form_drain()[0], Call::Post { route, .. } if route == "/api/coding-agents/a1b2/remove"));
}

#[test]
fn a_form_waits_until_every_field_is_valid() {
    let mut w = wiring();
    w.action("housekeeping");
    w.on_get("/api/settings", json!({ "housekeeping": { "enabled": true, "extraFolders": [] } }));
    let f = w.form.as_mut().unwrap();
    f.problems.insert("chats.n".into(), "Offer to remove after: enter a number from 1 to 999".into());
    f.outcome = Some(true);
    assert!(w.form_drain().is_empty());
    assert_eq!(w.form.as_ref().unwrap().note.as_ref().unwrap().0, Status::Bad);
    let f = w.form.as_mut().unwrap();
    f.problems.clear();
    f.value["extraFolders"] = json!(["/media/videos"]);
    f.outcome = Some(true);
    assert!(matches!(&w.form_drain()[0], Call::Post { body, .. } if body["housekeeping"]["addFolder"] == json!("/media/videos") && body["housekeeping"].get("extraFolders").is_none()));
}

#[test]
fn backup_health_and_phone_open_their_own_panels() {
    let mut w = wiring();
    let calls = w.action("action.backup");
    assert!(matches!(&calls[..], [Call::Panel(r)] if r.method == "GET" && r.route == "/api/backup"));
    assert!(matches!(w.panel, Some(Panel::Backup(_))));
    let calls = w.on_panel("view", Ok((200, json!({ "parts": [{ "id": "chats", "label": "Chats" }] }))));
    assert!(calls.is_empty());
    let Some(Panel::Backup(b)) = w.panel.as_mut() else { panic!() };
    b.save();
    assert!(matches!(&w.panel_drain()[..], [Call::Panel(r)] if r.route == "/api/backup/save" && r.body["parts"] == json!(["chats"])));
    let Some(Panel::Backup(b)) = w.panel.as_mut() else { panic!() };
    b.closed = true;
    w.panel_drain();
    assert!(w.panel.is_none());
    // A health fix that opens a page closes the panel and goes there.
    w.action("action.healthPage");
    let Some(Panel::Health(h)) = w.panel.as_mut() else { panic!() };
    h.fix("go:lab");
    w.panel_drain();
    assert!(w.panel.is_none() && w.go_to == Some("lab"));
    w.go_to = None;
    // A fix that names a Settings section shows it; one that names a Settings action runs it.
    w.action("action.healthPage");
    let Some(Panel::Health(h)) = w.panel.as_mut() else { panic!() };
    h.fix("go:section:devices");
    w.panel_drain();
    assert!(w.panel.is_none() && w.screen.section == "devices");
    w.action("action.healthPage");
    let Some(Panel::Health(h)) = w.panel.as_mut() else { panic!() };
    h.fix("go:action.backup");
    w.panel_drain();
    assert!(matches!(w.panel, Some(Panel::Backup(_))));
    w.panel = None;
    assert!(matches!(&w.action("action.pairPhone")[..], [Call::Panel(r)] if r.route == "/api/phone-access"));
}

#[test]
fn files_between_devices_opens_its_panel() {
    let mut w = wiring();
    assert!(matches!(&w.action("action.meshFiles")[..], [Call::Panel(r)] if r.route == "/api/net-files"));
    w.on_panel("view", Ok((200, json!({ "on": true, "bobs": [{ "name": "Den", "address": "100.64.0.2:7777" }], "brains": [], "inbox": [], "outbox": [] }))));
    let Some(Panel::MeshFiles(p)) = w.panel.as_mut() else { panic!() };
    p.path = "/home/x/a.zip".into();
    p.send(false);
    assert!(matches!(&w.panel_drain()[..], [Call::Panel(r)] if r.route == "/api/net-files/send"));
    // Offered: the lists are read again, without looking for the models a second time.
    assert!(matches!(&w.on_panel("send", Ok((200, json!({ "ok": true, "to": "Den" }))))[..], [Call::Panel(r)] if r.route == "/api/net-files?models=0"));
}

#[test]
fn the_knowledge_library_opens_its_panel_and_follows_a_running_job() {
    let mut w = wiring();
    let calls = w.action("action.knowledgeLibrary");
    let routes: Vec<&str> = calls.iter().filter_map(|c| if let Call::Panel(r) = c { Some(r.route.as_str()) } else { None }).collect();
    assert_eq!(routes, vec!["/api/knowledge/packs", "/api/knowledge/sources"]);
    w.on_panel("packs", Ok((200, json!({ "packs": [{ "id": "bench", "kind": "benchmark", "on": true }], "lookup": false }))));
    w.on_panel("sources", Ok((200, json!({ "sources": [{ "id": "wikipedia-physics", "job": { "state": "busy", "says": "Downloading" } }] }))));
    let Some(Panel::Library(l)) = w.panel.as_mut() else { panic!() };
    assert!(l.busy());
    l.sources = json!({ "sources": [{ "id": "wikipedia-physics", "job": { "state": "done" } }] });
    assert!(!l.busy());
    // Getting a pack starts it and reads the library again.
    let calls = w.on_panel("get", Ok((200, json!({ "ok": true, "id": "wikipedia-physics" }))));
    assert_eq!(calls.len(), 2);
    let Some(Panel::Library(l)) = w.panel.as_mut() else { panic!() };
    assert_eq!(l.note.1, "Started. It runs in the background; you can close this.");
    w.on_panel("get", Ok((400, json!({ "error": "no such source" }))));
    let Some(Panel::Library(l)) = w.panel.as_mut() else { panic!() };
    assert_eq!(l.note.1, "That did not work: no such source");
    // A meaning index being built is followed like a download, and a refusal says why.
    l.packs = json!({ "packs": [{ "id": "phys", "job": { "state": "busy", "says": "Building its meaning index: 32 of 900 pieces" } }], "embedModel": "embed-small" });
    assert!(l.busy());
    w.on_panel("meaning", Ok((200, json!({ "ok": false, "problems": ["Pick an embedding model in Settings > Tools > Search by meaning first."] }))));
    let Some(Panel::Library(l)) = w.panel.as_mut() else { panic!() };
    assert_eq!(l.note.1, "That did not work: Pick an embedding model in Settings > Tools > Search by meaning first.");
}

#[test]
fn appearance_settings_make_the_window_look() {
    let mut w = wiring();
    w.on_get("/api/settings", json!({ "style": { "theme": "my-ocean", "lamp": "mercury", "motion": "off",
        "custom": [{ "id": "my-ocean", "name": "Ocean", "colors": { "bg": "#e8f4f8", "accent": "#005f73" } }] }, "textSize": 120 }));
    assert!(w.screen.options["style.theme"].iter().any(|(i, l)| i == "my-ocean" && l == "Ocean"), "your themes join the Theme list");
    let l = w.look(true);
    assert!(!l.theme.dark && l.zoom == 1.2 && !l.motion);
    assert_eq!(l.theme.accent, lightsmith_ui::themes::hex("#005f73").unwrap(), "your theme keeps its own accent");
    // Picking a theme changes the look at once, before the brain answers.
    w.screen.set("style.theme", json!("dark"));
    let l = w.look(false);
    assert!(l.theme.dark);
    assert_eq!(l.theme.accent, accent("mercury", true), "Dark takes the accent colour");
    w.screen.set("style.theme", json!("system"));
    assert!(!w.look(false).theme.dark && w.look(true).theme.dark);
    // A theme id from Bob shows as the nearest of Lightsmith's, without saving anything.
    let mut w = wiring();
    w.on_get("/api/settings", json!({ "style": { "theme": "sandbar" } }));
    assert_eq!(w.screen.values["style.theme"], json!("light"));
    assert!(w.drain().is_empty());
}

#[test]
fn custom_themes_are_edited_as_a_list_and_get_ids() {
    let mut w = wiring();
    w.action("style.custom");
    w.on_get("/api/settings", json!({ "style": { "custom": [{ "id": "my-ocean", "name": "Ocean", "colors": { "bg": "#e8f4f8" } }] } }));
    let f = w.form.as_mut().unwrap();
    let mut list = f.value.as_array().unwrap().clone();
    list.push(json!({ "name": "Deep Sea", "colors": { "bg": "#001020" } }));
    f.value = json!(list);
    f.outcome = Some(true);
    let calls = w.form_drain();
    assert!(matches!(&calls[0], Call::Post { route, body, .. } if route == "/api/settings"
        && body["style"]["custom"][0]["id"] == json!("my-ocean") && body["style"]["custom"][1]["id"] == json!("my-deep-sea")));
}

#[test]
fn account_and_bot_rows_open_their_panels_and_closing_one_reads_the_rows_again() {
    let mut w = wiring();
    for (key, first) in [("action.telegram", "/api/telegram"), ("action.discord", "/api/discord"), ("action.emailAccount", "/api/email-account"), ("action.calendars", "/api/more-tools"), ("action.webServices", "/api/more-tools"), ("action.passwordCheck", "/api/settings")] {
        assert_eq!(w.rows[key]["type"], "action", "{key} has a row");
        let calls = w.action(key);
        assert!(matches!(&calls[0], Call::Panel(r) if r.route == first && r.method == "GET"), "{key}");
        let Some(Panel::Telegram(_) | Panel::Discord(_) | Panel::Email(_) | Panel::Calendars(_) | Panel::WebServices(_) | Panel::PasswordCheck(_)) = w.panel else { panic!("{key}") };
    }
    w.action("action.telegram");
    let Some(Panel::Telegram(p)) = w.panel.as_mut() else { panic!() };
    p.desk.closed = true;
    assert!(w.panel_drain().contains(&Call::Get { route: "/api/telegram".into() }));
    assert!(w.panel.is_none());
}

#[test]
fn pair_a_computer_opens_its_panel() {
    let mut w = wiring();
    let calls = w.action("action.pairDevice");
    assert!(matches!(w.panel, Some(Panel::Devices(_))));
    let routes: Vec<String> = calls.iter().filter_map(|c| match c { Call::Panel(r) => Some(r.route.clone()), _ => None }).collect();
    assert_eq!(routes, ["/api/bob-net/find", "/api/bob-net/pair"]);
}
