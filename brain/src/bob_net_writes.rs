// Bob-Net's writes that ask no other Bob (server.js), group "bob-net-writes", cut-over: "He answers" in a chat to
// another Bob (Node's netQuiet), and Calibrate Wi-Fi's refusals (calibrating changes this computer's network card: 501
// by name). The writes that talk to another Bob are bob_net_talk.rs's.

use crate::bob_net::home_on;
use crate::js::{self, get};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};

const ONLY_HERE: &str = "this replicant matrix only";

/// The body as Node's `await body(req).catch(() => ({}))` gives it: `{}` when there is none.
fn body(c: &Call) -> Value {
    c.body.clone().unwrap_or(json!({}))
}

/// `String(b.k || '')`. None when the body is null, which Node can't read (a TypeError).
fn field(b: &Value, k: &str) -> Option<String> {
    if b.is_null() {
        return None;
    }
    Some(match get(b, k) {
        x if js::truthy(x) => js::string(x),
        _ => String::new(),
    })
}

fn null_body() -> Reply {
    Reply::err(501, "not ported: a body of null (Node can't read its fields)")
}

/// net-overlay.js isNetChat: a chat with another Bob.
pub fn is_net_chat(id: &str) -> bool {
    id.strip_prefix("guest-net-").is_some_and(|h| h.len() == 12 && h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

/// POST /api/net-chat/answer: "He answers" in a chat to another Bob, held while this brain runs (Node's netQuiet).
pub fn post_net_chat_answer(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, ONLY_HERE);
    }
    let bd = body(c);
    let Some(id) = field(&bd, "sessionId") else { return null_body() };
    if !is_net_chat(&id) {
        return Reply::err(400, "not a chat to another Bob");
    }
    let mut q = b.net_quiet.lock().unwrap_or_else(|e| e.into_inner());
    if get(&bd, "answer") == Some(&json!(false)) {
        q.insert(id.clone());
    } else {
        q.remove(&id);
    }
    Reply::ok(json!({ "ok": true, "answer": !q.contains(&id) }))
}

/// POST /api/share-brains/wifi: Calibrate Wi-Fi and Put it back change this computer's network card (not ported).
pub fn post_wifi(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "The Wi-Fi can only be calibrated on this replicant matrix itself.");
    }
    let bd = body(c);
    if bd.is_null() {
        return null_body();
    }
    if get(&bd, "putBack") == Some(&json!(true)) {
        return Reply::err(501, "not ported yet: putting the Wi-Fi card's setting back (it changes this computer's network card)");
    }
    if get(&bd, "calibrate") != Some(&json!(true)) {
        return Reply::err(400, "Nothing asked.");
    }
    Reply::err(501, "not ported yet: calibrating the Wi-Fi (it changes this computer's network card)")
}

/// share-brains.js BAD_ADDRESS.
pub fn bad_address(cfg: &Value) -> &'static str {
    if home_on(cfg) {
        "That isn't an address I can use. It looks like 192.168.x.y:7777 (on this home network), 100.x.y.z:7777 or name.something.ts.net:7777."
    } else {
        "That isn't a Tailscale address. It looks like 100.x.y.z:7777 or name.something.ts.net:7777. For a plain home network, turn on \"Home network access\" first."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chats_to_other_bobs_are_known_by_their_id() {
        assert!(is_net_chat("guest-net-0123456789ab"));
        assert!(!is_net_chat("guest-net-0123456789AB") && !is_net_chat("guest-net-0123") && !is_net_chat("chat-1"));
    }
}
