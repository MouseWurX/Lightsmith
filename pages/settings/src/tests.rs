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
    assert_eq!(w.keys.len(), 391, "no setting is dropped");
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
    assert!((50..=58).contains(&shown), "{} switches show", shown);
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
    // A request with blanks opens as a form.
    assert!(w.action("share.borrow.bobs").is_empty());
    assert_eq!(w.editor.as_ref().unwrap().send.as_deref(), Some("/api/share-brains"));
    w.editor.as_mut().unwrap().text = "{ not json".into();
    assert!(w.editor_done(true).is_empty() && !w.editor.as_ref().unwrap().error.is_empty());
    w.editor.as_mut().unwrap().text = r#"{ "addBob": { "name": "Desk", "address": "100.64.0.2:7777", "passcode": "abcdef" } }"#.into();
    assert!(matches!(&w.editor_done(true)[0], Call::Post { body, .. } if body["addBob"]["name"] == "Desk"));
    // An object Bob edited in its own panel is edited here and saved through its route.
    w.on_get("/api/settings", json!({ "personality": { "wit": 2 } }));
    w.action("personality");
    assert!(w.editor.as_ref().unwrap().text.contains("\"wit\": 2"));
    w.editor.as_mut().unwrap().text = r#"{ "wit": 3 }"#.into();
    assert!(matches!(&w.editor_done(true)[0], Call::Save { body, .. } if body == &json!({ "personality": { "wit": 3 } })));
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
