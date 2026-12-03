// Bob-Net's writes from this window (bob_net_writes.rs, bob_net_talk.rs): Node's refusals, "He answers" held while the
// brain runs, and 501 where this computer's network card would be changed. Nothing here opens a listener or reaches
// another computer: the brain's wire reaches nobody (tests/bob_net_talk.rs has the Bobs that answer).

use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::path::PathBuf;

struct TestHome {
    root: PathBuf,
    brain: Brain,
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str, config: Value) -> TestHome {
    let root = std::env::temp_dir().join(format!("ls-bob-net-writes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), config.to_string()).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    TestHome { brain: Brain::with_machine(h, Machine::test()), root }
}

fn post(b: &Brain, path: &str, body: Value, local: bool) -> Reply {
    let mut c = Call::get(path);
    c.method = "POST".into();
    c.body = Some(body);
    c.local = local;
    let all: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
    let r = find(&all, "POST", path).expect("a ported route");
    (r.handle)(b, &c)
}

#[test]
fn he_answers_is_held_while_the_brain_runs() {
    let h = home("quiet", json!({}));
    let id = "guest-net-0123456789ab";
    let r = post(&h.brain, "/api/net-chat/answer", json!({ "sessionId": id, "answer": false }), true);
    assert_eq!((r.status, r.body), (200, json!({ "ok": true, "answer": false })));
    // Another brain for the same home (a twin) sees it too; a call without "answer" turns it back on.
    let r = post(&h.brain.twin(), "/api/net-chat/answer", json!({ "sessionId": id, "answer": "no" }), true);
    assert_eq!(r.body, json!({ "ok": true, "answer": true }));
    let r = post(&h.brain, "/api/net-chat/answer", json!({ "sessionId": "chat-1" }), true);
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("not a chat to another Bob")));
    assert_eq!(post(&h.brain, "/api/net-chat/answer", json!({ "sessionId": id }), false).status, 403);
    assert_eq!(post(&h.brain, "/api/net-chat/answer", Value::Null, true).status, 501);
}

#[test]
fn refusals_are_node_s_and_the_rest_is_named() {
    let h = home("refusals", json!({ "share": { "borrow": { "bobs": [{ "name": "Den", "address": "100.64.0.9:7777", "passcode": "made-up-passcode" }] } } }));
    let b = &h.brain;
    assert_eq!(post(b, "/api/share-brains/wifi", json!({}), true).body, json!({ "error": "Nothing asked." }));
    assert_eq!(post(b, "/api/share-brains/wifi", json!({ "calibrate": true }), true).status, 501);
    assert_eq!(post(b, "/api/share-brains/wifi", json!({ "putBack": true }), true).status, 501);
    assert_eq!(post(b, "/api/share-brains/wifi", json!({}), false).status, 403);
    // A call meant for another of your Bobs is refused unless it came through the door (Call.remote).
    for p in ["/api/bob-net/cards", "/api/bob-net/introduce", "/api/bob-net/carry"] {
        for local in [true, false] {
            let r = post(b, p, json!({}), local);
            assert_eq!((r.status, r.body["error"].clone()), (403, json!("only from another of your Bobs")), "{p}");
        }
    }
    let r = post(b, "/api/bob-net/carry-out", json!({ "sessionId": "x", "address": "192.0.2.9:7777" }), true);
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("That Bob isn't on your Bob-Net list.")));
    let r = post(b, "/api/bob-net/carry-out", json!({ "sessionId": "x", "address": "100.64.0.9:7777" }), true);
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("This chat is empty, so there's nothing to carry over.")));
    assert_eq!(post(b, "/api/bob-net/carry-out", Value::Null, true).status, 501);
    let r = post(b, "/api/bob-net/pair", json!({ "address": "nowhere" }), true);
    assert_eq!(r.body["error"], "That isn't an address I can use. It looks like 192.168.x.y (on this home network), 100.x.y.z or name.something.ts.net.");
    // This computer has no Tailscale address (the test computer has no network at all).
    let r = post(b, "/api/bob-net/pair", json!({ "address": "100.64.0.9:7777" }), true);
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("This replicant matrix isn't on Tailscale right now. Open Tailscale and sign in, then try again.")));
    assert_eq!(post(b, "/api/bob-net/pair", json!({}), false).status, 403);
    let r = post(b, "/api/bob-net/answer", json!({ "id": "a", "yes": true }), true);
    assert_eq!(r.body, json!({ "ok": false, "why": "That pairing card is too old now. Press Pair again on the other Bob." }));
    assert_eq!(post(b, "/api/share-brains", json!({}), false).status, 403);
    let r = post(b, "/api/share-brains", json!({ "mode": "sideways" }), true);
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Pick More Bobs or Bigger Bobs.")));
    // This home has no locked box (Rust never makes one), and config.json holds a passcode as typed: saving stops
    // rather than write it down plain, in Node's BoxStuck words.
    let before = std::fs::read(h.root.join("config.json")).unwrap();
    let r = post(b, "/api/share-brains", json!({ "lend": true }), true);
    assert_eq!((r.status, r.body["error"].clone()), (500, json!("Bob can't open his locked secrets (no key). Settings, This replicant matrix, Locked secrets can start a new box.")));
    assert_eq!(std::fs::read(h.root.join("config.json")).unwrap(), before);
    // Nothing was written.
    assert_eq!(std::fs::read_dir(h.root.join("home/inn/bob")).unwrap().count(), 0);
}

#[test]
fn without_home_network_access_a_pair_address_must_be_tailscale() {
    let h = home("tailscale-only", json!({ "remote": { "homeNet": false, "homeNetChosen": true } }));
    let r = post(&h.brain, "/api/bob-net/pair", json!({ "address": "192.0.2.4:7777" }), true);
    assert_eq!(r.body["error"], "That isn't a Tailscale address. It looks like 100.x.y.z or name.something.ts.net. For a plain home network, turn on \"Home network access\" first.");
}

#[test]
fn saving_with_secrets_unlocked_by_choice_writes_them_as_they_are() {
    let h = home("unlocked", json!({ "lockSecrets": false, "remote": { "enabled": true, "passcode": "made-up-door" } }));
    let r = post(&h.brain, "/api/share-brains", json!({ "lend": true, "scutMbps": 100 }), true);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!((r.body["lend"].clone(), r.body["scutMbps"].clone(), r.body["lenders"].clone()), (json!(true), json!(100), json!([])));
    let saved: Value = serde_json::from_slice(&std::fs::read(h.root.join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["remote"]["passcode"], json!("made-up-door"), "lockSecrets false: Node writes them as they are");
    assert_eq!((saved["share"]["lend"].clone(), saved["share"]["scutMbpsChosen"].clone()), (json!(true), json!(true)));
}
