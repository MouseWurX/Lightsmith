// Bob-Net's writes (server.js), group "bob-net-writes", cut-over: the answers that need no other Bob, no network and
// none of Node's memory of other Bobs. Rust never says hello to another Bob, pairs, introduces or lends a card (as
// bob_net.rs's reads), so what would ask one answers 501 by name, after Node's own refusals.
//
// Node's door decides who is "remote" (signed in through the phone door, on an address it serves). The Rust brain
// only knows whether a call came from this computer: a call from here is never remote, so routes for another of your
// Bobs refuse it as Node does; a call from elsewhere might be one, which only Node's door can tell (501).

use crate::bob_net::{bob_address_ok, home_on, listed_bobs};
use crate::js::{self, get};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};

const ONLY_HERE: &str = "this replicant matrix only";
const FROM_BOBS: &str = "only from another of your Bobs";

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

/// POST /api/bob-net/cards, /introduce and /carry: for another of your Bobs, through the door only.
pub fn post_from_bobs(_b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, FROM_BOBS);
    }
    Reply::err(501, "not ported yet: a call from another of your Bobs (Node's door decides who is signed in)")
}

/// share-brains.js BAD_ADDRESS.
pub fn bad_address(cfg: &Value) -> &'static str {
    if home_on(cfg) {
        "That isn't an address I can use. It looks like 192.168.x.y:7777 (on this home network), 100.x.y.z:7777 or name.something.ts.net:7777."
    } else {
        "That isn't a Tailscale address. It looks like 100.x.y.z:7777 or name.something.ts.net:7777. For a plain home network, turn on \"Home network access\" first."
    }
}

const PAIR_ONLY_HERE: &str = "Pairing can only be done on this replicant matrix itself.";

/// POST /api/bob-net/pair: Pair with the Bob at an address (bob-net-pair.js pairWith). An address that can't be one is
/// refused as Node refuses it; pairing itself asks the other Bob over the network (not ported).
pub fn post_pair(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, PAIR_ONLY_HERE);
    }
    let bd = body(c);
    if bd.is_null() {
        return null_body();
    }
    let cfg = b.cfg();
    let a = match get(&bd, "address") {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    match bob_address_ok(&cfg, &a) {
        Some(false) => Reply::err(400, &bad_address(&cfg).replace(":7777", "")),
        _ => Reply::err(501, "not ported yet: pairing with another Bob (it asks him over the network)"),
    }
}

/// POST /api/bob-net/answer: Yes or No on a pairing card (bob-net-pair.js answer). Rust never shows one, as it is
/// never asked (bob_net.rs), so every card reads as too old, as Node's does once it has gone.
pub fn post_pair_answer(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, PAIR_ONLY_HERE);
    }
    if body(c).is_null() {
        return null_body();
    }
    Reply::ok(json!({ "ok": false, "why": "That pairing card is too old now. Press Pair again on the other Bob." }))
}

/// POST /api/bob-net/carry-out: send this chat to another of your Bobs (carry.js sendCarry). A Bob that isn't on the
/// list is refused as Node refuses it; sending signs in through his door (not ported).
pub fn post_carry_out(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Chats can only be sent from this replicant matrix itself.");
    }
    let bd = body(c);
    let Some(address) = field(&bd, "address") else { return null_body() };
    let cfg = b.cfg();
    let bobs = match listed_bobs(&cfg) {
        Ok(v) => v,
        Err(why) => return Reply::err(501, why),
    };
    if !bobs.iter().any(|x| get(x, "address") == Some(&json!(address))) {
        return Reply::err(400, "That Bob isn't on your Bob-Net list.");
    }
    Reply::err(501, "not ported yet: carrying a chat over to another Bob (it signs in through his door)")
}

/// POST /api/share-brains: Settings' Bob-Net page saved (cleanSharePatch, saveShare). Not ported yet: config.json is
/// written back with its secrets locked (writeSecretJson), and a change can ask every listed Bob again.
pub fn post_share_brains(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Sharing brains can only be changed on this replicant matrix itself.");
    }
    Reply::err(501, "not ported yet: saving Bob-Net's settings (config.json written back with its secrets locked)")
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
