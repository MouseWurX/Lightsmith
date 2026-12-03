// Bob-Net's writes that talk to another Bob, and what another Bob sends here (share-brains.js cleanSharePatch and
// saveShare, carry.js, net-cards.js, bob-net-party.js Introductions, server.js's door). Group "bob-net-talk",
// cut-over: these hold Node's memory of the other Bobs (their hellos, the introductions, the cards shown from them),
// so Node and Rust must not both answer them.
//
// Who is calling: a call from this computer is `local`; a call through the door is `remote` (bob-core works that out
// as server.js does: the door open, a Host the door serves, an address Tailscale or this home network gives, and the
// door's cookie). Routes for another of your Bobs refuse a local call, as Node's do.

use crate::bob_net::{clean_address, home_on, is_tailscale_ip};
use crate::js::{self, get, truthy};
use crate::lenders::{self, addr_text, door_open, net_cfg, passcode_of, MAX_BOBS};
use crate::net_here::{same_net, Nic};
use crate::pairing::{broadcast, PAIR};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};

const FROM_BOBS: &str = "only from another of your Bobs";

fn log(b: &Brain, kind: &str, text: &str) {
    crate::logbook::log(&b.cfg(), kind, text);
}

fn body(c: &Call) -> Value {
    c.body.clone().unwrap_or(json!({}))
}

fn null_body() -> Reply {
    Reply::err(501, "not ported: a body that isn't an object (Node can't read its fields)")
}

/// server.js fromTailscaleOrLocal and fromAllowed: loopback or Tailscale, or this home network while Home network
/// access is on.
pub fn from_allowed(b: &Brain, cfg: &Value, addr: &str) -> bool {
    let a = addr.strip_prefix("::ffff:").unwrap_or(addr);
    if a == "127.0.0.1" || a == "::1" {
        return true;
    }
    if let Some(rest) = a.strip_prefix("100.") {
        let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if rest[n.len()..].starts_with('.') && n.parse::<u32>().is_ok_and(|x| (64..=127).contains(&x)) {
            return true;
        }
    }
    crate::pairing::remote_home(cfg) && crate::pairing::door_ips_now(b).iter().any(|m| same_net(&m.address, addr, &m.netmask) && crate::bob_net::is_home_ip(addr))
}

// ---------------------------------------------------------------- Settings' Bob-Net page saved (cleanSharePatch)

const WHEN: &[&str] = &["gaming", "busy", "always"];
const SCUT_MBPS: &[f64] = &[50.0, 100.0, 300.0, 400.0, 1000.0];
const SCUT_AUTO: f64 = 400.0;

fn has(b: &Value, k: &str) -> bool {
    b.as_object().is_some_and(|o| o.contains_key(k))
}

/// share-brains.js cleanName.
fn clean_name(v: Option<&Value>) -> String {
    let s = passcode_of(v);
    let c: String = s.chars().filter(|c| !(('\u{0}'..='\u{1f}').contains(c) || *c == '<' || *c == '>')).collect();
    js::slice(js::trim(&c), 40)
}

/// wifi-tune.js cleanWifiWas: what Calibrate Wi-Fi changed, kept so Put it back can undo it, or None.
pub fn clean_wifi_was(w: Option<&Value>) -> Option<Value> {
    let w = w.filter(|w| w.is_object())?;
    let s = |k: &str, n: usize| js::slice(&passcode_of(get(w, k)), n);
    let (adapter, setting, value) = (s("adapter", 200), s("setting", 200), s("value", 200));
    if adapter.is_empty() || setting.is_empty() {
        return None;
    }
    let mut o = json!({ "adapter": adapter, "setting": setting, "value": value });
    if let Some(v) = get(w, "values").and_then(Value::as_array) {
        o["values"] = Value::Array(v.iter().take(20).map(|x| json!(js::slice(&js::string(Some(x)), 200))).collect());
    }
    Some(o)
}

/// job-pick.js cleanJobPick with the Bobs on the list (a first pick must be one of them, when there are any).
pub fn clean_job_pick(p: Option<&Value>, bobs: &[Value]) -> Value {
    const RULES: &[&str] = &["leastBusy", "fastest", "biggest", "closest", "computers"];
    const KINDS: &[&str] = &["pictures", "video", "music", "sfx", "model3d", "web", "think", "room"];
    let empty = json!({});
    let x = p.filter(|v| v.is_object()).unwrap_or(&empty);
    let rules: Vec<String> = match get(x, "rules").and_then(Value::as_array) {
        Some(a) => {
            let mut seen: Vec<String> = vec![];
            for r in a.iter().map(|r| js::string(Some(r))).filter(|r| RULES.contains(&r.as_str())) {
                if !seen.contains(&r) {
                    seen.push(r);
                }
            }
            seen
        }
        None => vec!["leastBusy".into()],
    };
    let known: Vec<String> = bobs.iter().map(|b| addr_text(get(b, "address"))).collect();
    let mut first = Map::new();
    if let Some(f) = get(x, "first").filter(|f| f.is_object()) {
        for k in KINDS {
            if let Some(Value::String(a)) = get(f, k) {
                if bobs.is_empty() || known.contains(a) {
                    first.insert((*k).into(), json!(js::slice(a, 120)));
                }
            }
        }
    }
    let mq = js::number(get(x, "maxQueue"));
    json!({
        "rules": rules,
        "homeOnly": js::is_true(get(x, "homeOnly")),
        "computersOnly": js::is_true(get(x, "computersOnly")),
        "maxQueue": if [0.0, 1.0, 2.0, 3.0, 5.0].contains(&mq) { js::num(mq) } else { json!(0) },
        "first": first,
    })
}

/// job-pick.js isDefaultPick.
fn is_default_pick(p: Option<&Value>) -> bool {
    let c = clean_job_pick(p, &[]);
    c["rules"] == json!(["leastBusy"]) && c["homeOnly"] == json!(false) && c["computersOnly"] == json!(false) && c["maxQueue"] == json!(0) && c["first"].as_object().is_some_and(|f| f.is_empty())
}

/// share-brains.js cleanSharePatch: a change from Settings (or a pairing's addBob), checked. Ok(share) to save, or
/// Err(Node's words). `home` is the home addresses a Bob's address may be on (homeIps from Settings, the door's from
/// pairing). Err starting "not ported" for what Node can't read (it throws).
pub fn clean_share_patch(cfg: &Value, b: &Value, home: &[Nic]) -> Result<Value, String> {
    if !b.is_object() {
        return Err("not ported: a body that isn't an object (Node can't read its fields)".into());
    }
    let empty = json!({});
    let cur = js::at(cfg, &["share"]).filter(|s| truthy(Some(s))).unwrap_or(&empty);
    let cb = get(cur, "borrow").filter(|s| truthy(Some(s))).unwrap_or(&empty);
    let t = |v: &Value, k: &str| js::is_true(get(v, k));
    let mut bobs: Vec<Value> = match get(cb, "bobs") {
        Some(v) if truthy(Some(v)) => match v.as_array() {
            Some(a) if a.iter().all(|x| !x.is_null()) => a.clone(),
            _ => return Err("not ported: a Bob-Net list that isn't a list of Bobs (Node fails on it)".into()),
        },
        _ => vec![],
    };
    let mbps = js::number(get(cur, "scutMbps"));
    let mut next = Map::new();
    for k in ["lend", "takeJobs", "passAlong", "lendCard", "lendFreesOwn", "lendChecks", "cardsEverywhere"] {
        next.insert(k.into(), json!(t(cur, k)));
    }
    next.insert("homeNet".into(), json!(js::not_false(get(cur, "homeNet"))));
    next.insert("scut".into(), json!(t(cur, "scut")));
    next.insert("scutMbps".into(), js::num(if SCUT_MBPS.contains(&mbps) { mbps } else { SCUT_AUTO }));
    if t(cur, "scutMbpsChosen") {
        next.insert("scutMbpsChosen".into(), json!(true));
    }
    next.insert("scutSeal".into(), json!(js::not_false(get(cur, "scutSeal"))));
    next.insert("linkDebug".into(), json!(t(cur, "linkDebug")));
    if let Some(w) = clean_wifi_was(get(cur, "wifiWas")) {
        next.insert("wifiWas".into(), w);
    }
    next.insert("spread".into(), json!(js::str_in(get(cur, "spread"), &["toobig", "big"]).unwrap_or("off")));
    let mut borrow = Map::new();
    borrow.insert("on".into(), json!(t(cb, "on")));
    borrow.insert("jobs".into(), json!(t(cb, "jobs")));
    borrow.insert("checks".into(), json!(t(cb, "checks")));
    borrow.insert("when".into(), json!(js::str_in(get(cb, "when"), WHEN).unwrap_or("gaming")));
    let pick = get(cb, "pick").filter(|p| truthy(Some(p)) && !is_default_pick(Some(p))).map(|p| clean_job_pick(Some(p), &bobs));
    let set = |next: &mut Map<String, Value>, k: &str, v: Value| {
        next.insert(k.into(), v);
    };
    for k in ["lend", "takeJobs", "passAlong", "lendChecks", "cardsEverywhere"] {
        if has(b, k) {
            set(&mut next, k, json!(js::is_true(get(b, k))));
        }
    }
    if has(b, "askChecks") {
        borrow.insert("checks".into(), json!(js::is_true(get(b, "askChecks"))));
    }
    if has(b, "mode") {
        match get(b, "mode").and_then(Value::as_str) {
            Some("more") => {
                set(&mut next, "lendCard", json!(false));
                set(&mut next, "spread", json!("off"));
            }
            Some("bigger") => {
                set(&mut next, "lendCard", json!(true));
                if next["spread"] == json!("off") {
                    set(&mut next, "spread", json!("toobig"));
                }
                if bobs.is_empty() {
                    return Err("Bigger Bobs needs another Bob to pool with. Add one of your other Bobs first.".into());
                }
            }
            _ => return Err("Pick More Bobs or Bigger Bobs.".into()),
        }
    }
    for k in ["lendCard", "lendFreesOwn", "scut", "linkDebug"] {
        if has(b, k) {
            set(&mut next, k, json!(js::is_true(get(b, k))));
        }
    }
    for k in ["homeNet", "scutSeal"] {
        if has(b, k) {
            set(&mut next, k, json!(js::not_false(get(b, k))));
        }
    }
    if has(b, "scutMbps") {
        if get(b, "scutMbps") == Some(&json!("auto")) {
            set(&mut next, "scutMbps", js::num(SCUT_AUTO));
            set(&mut next, "scutMbpsChosen", json!(false));
        } else {
            let n = js::number(get(b, "scutMbps"));
            if !SCUT_MBPS.contains(&n) {
                return Err("Pick a speed cap for SCUT.".into());
            }
            set(&mut next, "scutMbps", js::num(n));
            set(&mut next, "scutMbpsChosen", json!(true));
        }
    }
    if has(b, "spread") {
        match get(b, "spread").and_then(Value::as_str) {
            Some(s @ ("off" | "toobig" | "big")) => set(&mut next, "spread", json!(s)),
            _ => return Err("Pick when to spread a brain.".into()),
        }
    }
    if has(b, "sendJobs") {
        borrow.insert("jobs".into(), json!(js::is_true(get(b, "sendJobs"))));
    }
    if has(b, "when") {
        match get(b, "when").and_then(Value::as_str).filter(|w| WHEN.contains(w)) {
            Some(w) => {
                borrow.insert("when".into(), json!(w));
            }
            None => return Err("Pick when to borrow.".into()),
        }
    }
    let mut pick = pick;
    if has(b, "jobPick") {
        let mut merged = clean_job_pick(pick.as_ref(), &[]).as_object().cloned().unwrap_or_default();
        if let Some(Value::Object(o)) = get(b, "jobPick") {
            for (k, v) in o {
                merged.insert(k.clone(), v.clone());
            }
        } else if let Some(Value::Array(a)) = get(b, "jobPick") {
            for (i, v) in a.iter().enumerate() {
                merged.insert(i.to_string(), v.clone());
            }
        }
        let pk = clean_job_pick(Some(&Value::Object(merged)), &bobs);
        pick = if is_default_pick(Some(&pk)) { None } else { Some(pk) };
    }
    if let Some(add) = get(b, "addBob").filter(|a| truthy(Some(a))) {
        let address = lenders::clean_bob_address(cfg, &passcode_of(get(add, "address")), home);
        let Some(address) = address else { return Err(crate::bob_net_writes::bad_address(cfg).into()) };
        let passcode = js::trim(&passcode_of(get(add, "passcode"))).to_string();
        let old = bobs.iter().position(|x| addr_text(get(x, "address")) == address).or_else(|| bobs.iter().position(|x| get(x, "home") == Some(&json!(address)) || get(x, "ts") == Some(&json!(address))));
        if old.is_none() && js::len16(&passcode) < 6 {
            return Err("Type that Bob's passcode (at least 6 characters).".into());
        }
        if !passcode.is_empty() && js::len16(&passcode) > 64 {
            return Err("That passcode is too long.".into());
        }
        let name = clean_name(get(add, "name"));
        let name = if name.is_empty() { address.split(':').next().unwrap_or("").split('.').next().unwrap_or("").to_string() } else { name };
        let pass = if passcode.is_empty() { old.and_then(|i| get(&bobs[i], "passcode").cloned()).unwrap_or(Value::Null) } else { json!(passcode) };
        let mut entry = Map::new();
        entry.insert("name".into(), json!(name));
        entry.insert("address".into(), json!(address));
        entry.insert("passcode".into(), pass);
        if let Some(i) = old {
            for k in ["address", "home", "ts"] {
                let at = get(&bobs[i], k);
                if truthy(at) && at != Some(&json!(address)) {
                    let text = js::string(at);
                    let k2 = if is_tailscale_ip(text.split(':').next().unwrap_or("")) { "ts" } else { "home" };
                    entry.insert(k2.into(), at.cloned().unwrap_or(Value::Null));
                }
            }
        }
        let mut kept: Vec<Value> = bobs.iter().enumerate().filter(|(i, x)| Some(*i) != old && addr_text(get(x, "address")) != address).map(|(_, x)| x.clone()).collect();
        // JSON.stringify leaves out a passcode that was undefined.
        if entry.get("passcode") == Some(&Value::Null) {
            entry.shift_remove("passcode");
        }
        kept.push(Value::Object(entry));
        bobs = kept;
        if bobs.len() > MAX_BOBS {
            return Err(format!("Up to {MAX_BOBS} Bobs."));
        }
    }
    if let Some(rm) = get(b, "removeBob").filter(|r| truthy(Some(r))) {
        let text = js::string(Some(rm));
        let gone = lenders::clean_bob_address(cfg, &text, home).or_else(|| clean_address(&text)).unwrap_or(text);
        bobs.retain(|x| get(x, "address") != Some(&json!(gone)));
    }
    if let Some(order) = get(b, "order").and_then(Value::as_array) {
        let cleaned: Vec<Option<String>> = order.iter().map(|x| lenders::clean_bob_address(cfg, &passcode_of(Some(x)), home)).collect();
        let at = |a: Option<&Value>| -> usize {
            let a = a.and_then(Value::as_str);
            cleaned.iter().position(|c| c.as_deref() == a && a.is_some()).unwrap_or(99)
        };
        bobs.sort_by_key(|x| at(get(x, "address")));
    }
    if has(b, "borrow") {
        borrow.insert("on".into(), json!(js::is_true(get(b, "borrow"))));
    }
    let ask_checks = has(b, "askChecks") && borrow["checks"] == json!(true);
    let spread_on = has(b, "spread") && next["spread"] != json!("off");
    if (borrow["on"] == json!(true) || borrow["jobs"] == json!(true) || ask_checks || spread_on) && bobs.is_empty() {
        return Err("Add one of your other Bobs first.".into());
    }
    borrow.insert("bobs".into(), Value::Array(bobs));
    if let Some(p) = pick {
        borrow.insert("pick".into(), p);
    }
    next.insert("borrow".into(), Value::Object(borrow));
    Ok(Value::Object(next))
}

/// share-brains.js shareView, with the Bobs on the list (`cfg` with their passcodes, for passcodeSet).
pub fn share_view(cfg: &Value) -> Result<Value, String> {
    let mut v = crate::bob_net::share_view(cfg, &passcode_of(js::at(cfg, &["remote", "passcode"])));
    let raw = js::at(cfg, &["share", "borrow", "bobs"]);
    let list: Vec<Value> = match raw {
        Some(x) if truthy(Some(x)) => match x.as_array() {
            Some(a) if a.iter().all(|x| !x.is_null()) => a.clone(),
            _ => return Err("not ported: a Bob-Net list that isn't a list of Bobs (Node fails on it)".into()),
        },
        _ => vec![],
    };
    let bobs: Vec<Value> = list
        .iter()
        .map(|x| {
            let mut o = Map::new();
            for k in ["name", "address"] {
                if let Some(v) = get(x, k) {
                    o.insert(k.into(), v.clone());
                }
            }
            o.insert("passcodeSet".into(), json!(js::len16(&passcode_of(get(x, "passcode"))) >= 6));
            Value::Object(o)
        })
        .collect();
    v["borrow"]["bobs"] = Value::Array(bobs);
    v["borrow"]["pick"] = clean_job_pick(js::at(cfg, &["share", "borrow", "pick"]), &list);
    Ok(v)
}

/// The page's answer. `saved`: the share just written, which Node then holds as cfg.share (saveShare), so the answer
/// shows it as saved even where a fresh read would put a new default over it.
fn share_answer(b: &Brain, saved: Option<&Value>) -> Reply {
    let mut cfg = net_cfg(b);
    if let (Some(s), Some(o)) = (saved, cfg.as_object_mut()) {
        o.insert("share".into(), s.clone());
    }
    let list = match lenders::bobs(&cfg, &lenders::home_now(b)) {
        Ok(l) => l,
        Err(why) => return Reply::err(501, why),
    };
    match share_view(&cfg) {
        Ok(mut v) => {
            v["lenders"] = Value::Array(lenders::lender_status(b, &list));
            v["introductions"] = intro_view(b);
            Reply::ok(v)
        }
        Err(e) => Reply::err(501, &e),
    }
}

/// GET /api/share-brains: Settings' Bob-Net page, with each Bob's last hello. This computer only.
pub fn get_share_brains(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Sharing brains can only be changed on this replicant matrix itself.");
    }
    share_answer(b, None)
}

/// POST /api/share-brains: Settings' Bob-Net page saved: config.json written back with its secrets locked, the
/// hellos forgotten, every Bob asked again when asked or when spreading was just switched on.
pub fn post_share_brains(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Sharing brains can only be changed on this replicant matrix itself.");
    }
    let bd = body(c);
    let cfg = net_cfg(b);
    let share = match clean_share_patch(&cfg, &bd, &lenders::home_now(b)) {
        Ok(s) => s,
        Err(e) if e.starts_with("not ported") => return Reply::err(501, &e),
        Err(e) => return Reply::err(400, &e),
    };
    let was_borrowing = js::is_true(js::at(&cfg, &["share", "borrow", "on"]));
    let was_spread = match js::at(&cfg, &["share", "spread"]) {
        x if truthy(x) => js::string(x),
        _ => "off".into(),
    };
    if let Err(e) = lenders::save_share(b, &share) {
        return Reply::err(500, &e);
    }
    let on = share["borrow"]["on"] == json!(true);
    if was_borrowing != on {
        let keys: Vec<String> = bd.as_object().map(|o| o.keys().filter(|k| *k != "check").cloned().collect()).unwrap_or_default();
        let asked = if keys.is_empty() { "no change asked".to_string() } else { keys.join(", ") };
        log(b, "borrow", &format!("Borrow a brain switched {} (Settings, {asked})", if on { "on" } else { "off" }));
    }
    lenders::forget_hellos(b);
    let onoff = |v: &Value| if v == &json!(true) { "on" } else { "off" };
    let borrow_word = if on { js::string(Some(&share["borrow"]["when"])) } else { "off".into() };
    let n = share["borrow"]["bobs"].as_array().map_or(0, Vec::len);
    log(b, "settings", &format!("share brains: lend card {}, spread {}, lend {}, borrow {borrow_word}, pass along {}, {n} Bob(s)", onoff(&share["lendCard"]), js::string(Some(&share["spread"])), onoff(&share["lend"]), onoff(&share["passAlong"])));
    if truthy(get(&bd, "check")) || (was_spread == "off" && share["spread"] != json!("off")) {
        let cfg = net_cfg(b);
        if let Ok(list) = lenders::bobs(&cfg, &lenders::home_now(b)) {
            lenders::hello_all(b, &list, true);
        }
    }
    if share["passAlong"] == json!(true) {
        intro_soon(b, 500);
    }
    share_answer(b, Some(&share))
}

// ---------------------------------------------------------------- Pair Bobs (bob-net-pair.js pairWith, answer)

const PAIR_ONLY_HERE: &str = "Pairing can only be done on this replicant matrix itself.";

/// POST /api/bob-net/pair: Pair with the Bob at an address. Waits for his answer to the first ask, then collects the
/// rest in the background (the pairing card's Yes over there).
pub fn post_pair(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, PAIR_ONLY_HERE);
    }
    let bd = body(c);
    if bd.is_null() {
        return null_body();
    }
    let a = match get(&bd, "address") {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let r = crate::pairing::pair_with(b, &a, None, "");
    Reply::json(if truthy(get(&r, "error")) { 400 } else { 200 }, r)
}

/// POST /api/bob-net/answer: Yes or No on a pairing card. A Yes that took forgets every hello, so the new Bob is
/// asked afresh.
pub fn post_pair_answer(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, PAIR_ONLY_HERE);
    }
    let bd = body(c);
    if bd.is_null() {
        return null_body();
    }
    let yes = get(&bd, "yes") == Some(&json!(true));
    let r = crate::pairing::answer(b, get(&bd, "id"), yes);
    if truthy(get(&r, "ok")) && yes {
        lenders::forget_hellos(b);
    }
    Reply::ok(r)
}

// ---------------------------------------------------------------- Carry on on another Bob (carry.js)

const CARRY_MAX: usize = 200;
const CARRY_CHARS: usize = 6000;
pub const CARRY_OFF: &str = "That Bob isn't taking chats from your other Bobs. On that replicant matrix: Settings, Bob-Net, Accept chats.";

/// carry.js clean: no control characters but tab and line ends, cut to n.
fn carry_clean(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let c: String = s.chars().filter(|c| !matches!(*c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}')).collect();
    js::slice(&c, n)
}

/// carry.js carryMessages: what you and Bob said, oldest first, the last 200.
pub fn carry_messages(msgs: &[Value]) -> Vec<Value> {
    let out: Vec<Value> = msgs
        .iter()
        .filter(|m| truthy(Some(m)) && matches!(get(m, "role").and_then(Value::as_str), Some("user" | "assistant")) && !truthy(get(m, "tool_calls")))
        .map(|m| {
            let role = js::string(get(m, "role"));
            let text = match get(m, "text") {
                Some(t) if role == "user" && !t.is_null() => Some(t),
                _ => get(m, "content"),
            };
            json!({ "role": role, "content": js::trim(&carry_clean(text, CARRY_CHARS)) })
        })
        .filter(|m| m["content"] != json!(""))
        .collect();
    let n = out.len();
    out[n.saturating_sub(CARRY_MAX)..].to_vec()
}

/// POST /api/bob-net/carry-out: send this chat to another of your Bobs, through his door (carry.js sendCarry).
pub fn post_carry_out(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Chats can only be sent from this replicant matrix itself.");
    }
    let bd = body(c);
    if bd.is_null() {
        return null_body();
    }
    let id = passcode_of(get(&bd, "sessionId"));
    let address = passcode_of(get(&bd, "address"));
    let cfg = net_cfg(b);
    let list = match lenders::bobs(&cfg, &lenders::home_now(b)) {
        Ok(l) => l,
        Err(why) => return Reply::err(501, why),
    };
    let msgs = match crate::chats::whole_chat(b, &id) {
        Ok(m) => m,
        Err(_) => return Reply::err(500, crate::chats::LOCKED),
    };
    let refs: Vec<&Value> = msgs.iter().collect();
    let title = crate::chats::chat_title(&refs);
    let from = crate::net_here::my_name(&b.machine);
    let Some(bob) = list.iter().find(|x| get(x, "address") == Some(&json!(address))) else { return Reply::err(400, "That Bob isn't on your Bob-Net list.") };
    let name = js::string_or_empty(get(bob, "name"));
    let words = carry_messages(&msgs);
    if words.is_empty() {
        return Reply::err(400, "This chat is empty, so there's nothing to carry over.");
    }
    let r = match lenders::call(b, bob, "/api/bob-net/carry", "POST", Some(&json!({ "from": from, "title": title, "msgs": words })), 15000) {
        Ok(r) => r,
        Err(e) => return Reply::err(400, &format!("Couldn't reach {name}: {e}")),
    };
    let status = r.status();
    let j = r.json();
    if status == 404 {
        return Reply::err(400, &format!("{name} is an older Bob that can't take chats yet. Update him first."));
    }
    if truthy(get(&j, "off")) || status == 409 {
        return Reply::err(400, &CARRY_OFF.replace("That Bob", &name));
    }
    if !truthy(get(&j, "ok")) {
        let e = get(&j, "error").filter(|e| truthy(Some(e))).cloned().unwrap_or_else(|| json!(format!("{name} didn't take it.")));
        return Reply::json(400, json!({ "error": e }));
    }
    let n = get(&j, "messages").cloned().unwrap_or(Value::Null);
    log(b, "bob-net", &format!("carried chat {} over to {name} ({} messages)", js::slice(&id, 40), js::string(Some(&n))));
    let mut out = json!({ "ok": true, "to": name });
    if let Some(i) = get(&j, "id") {
        out["id"] = i.clone();
    }
    if !n.is_null() {
        out["messages"] = n;
    }
    Reply::ok(out)
}

/// POST /api/bob-net/carry: another of your Bobs (or your phone) hands this Bob a chat (carry.js receiveCarry).
pub fn post_carry(b: &Brain, c: &Call) -> Reply {
    if !c.remote {
        return Reply::err(403, FROM_BOBS);
    }
    let bd = body(c);
    let cfg = b.cfg();
    if !js::is_true(get(&cfg, "carryIn")) {
        return Reply::json(409, json!({ "error": CARRY_OFF, "off": true }));
    }
    let src: Vec<Value> = js::concat_list(get(&bd, "msgs"));
    let msgs = carry_messages(&src);
    if msgs.is_empty() {
        return Reply::err(400, "That chat is empty.");
    }
    let sid = passcode_of(get(&bd, "sessionId"));
    let from_phone = sid.starts_with("phone-");
    let f = carry_clean(get(&bd, "from"), 40).chars().filter(|c| !"<>\"'`".contains(*c)).collect::<String>();
    let f = js::trim(&f).to_string();
    let from = if !f.is_empty() { f } else if from_phone { "your phone".into() } else { "another of your Bobs".into() };
    let title = js::trim(&js::squash_space(&carry_clean(get(&bd, "title"), 70))).to_string();
    let title = if title.is_empty() { "A carried-over chat".to_string() } else { title };
    let tail = sid.strip_prefix("phone-").unwrap_or("");
    let id = if from_phone && (1..=16).contains(&tail.len()) && tail.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) { sid.clone() } else { format!("carried-{}", crate::crypto::random_hex(4)) };
    let at = js::now_ms();
    let n = msgs.len();
    let mut out: Vec<Value> = msgs
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut m = m.clone();
            m["at"] = js::num(at - (n - i) as f64);
            m["id"] = json!(crate::agent::live::new_msg_id());
            json!({ "role": m["role"], "content": m["content"], "at": m["at"], "id": m["id"] })
        })
        .collect();
    out[0]["chatTitle"] = json!(title);
    out[0]["from"] = json!("bob-net");
    out[0]["fromBob"] = json!(from);
    let split = n.saturating_sub(40);
    let mut keep: Vec<Value> = out[split..].to_vec();
    let older: Vec<Value> = out[..split].to_vec();
    if !older.is_empty() {
        keep[0]["chatTitle"] = json!(title);
        keep[0]["from"] = json!("bob-net");
        keep[0]["fromBob"] = json!(from);
    }
    let dir = crate::chats::session_dir(b);
    let _ = std::fs::create_dir_all(&dir);
    let older_file = dir.join(format!("{}.older.json", crate::chats::safe_id(&id)));
    let chat_file = dir.join(format!("{}.json", crate::chats::safe_id(&id)));
    let older: Vec<Value> = older
        .iter()
        .map(|m| {
            let mut o = json!({ "id": m["id"], "at": m["at"], "role": m["role"], "content": m["content"] });
            if truthy(m.get("chatTitle")) {
                o["chatTitle"] = m["chatTitle"].clone();
                o["from"] = m["from"].clone();
            }
            o
        })
        .collect();
    let wrote = if older.is_empty() { std::fs::remove_file(&older_file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) } else { crate::saving::save_json(&older_file, &Value::Array(older), 0) }.and_then(|_| crate::saving::save_json(&chat_file, &Value::Array(keep), 0));
    if let Err(e) = wrote {
        return Reply::err(500, &e.to_string());
    }
    log(b, "bob-net", &format!("took a chat from {from}: \"{title}\" ({n} messages)"));
    broadcast(b, json!({ "type": "carried", "id": id, "title": title, "from": from }));
    Reply::ok(json!({ "ok": true, "id": id, "title": title, "messages": n, "from": from }))
}

// ---------------------------------------------------------------- OK cards on all your Bobs (net-cards.js)

/// The cards from other Bobs shown here: id -> (his address, who it's from), in the order they came.
#[derive(Default)]
pub struct CardMem {
    pub shown: Vec<(String, String, String)>,
}

fn cards_on(cfg: &Value) -> bool {
    js::is_true(js::at(cfg, &["share", "cardsEverywhere"]))
}

fn st(v: Option<&Value>, n: usize) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        x => js::slice(&js::string(x), n),
    }
}

/// net-cards.js cardForNet: the parts of a card another Bob can show and answer.
pub fn card_for_net(ev: &Value) -> Option<Value> {
    if !truthy(Some(ev)) || get(ev, "type") != Some(&json!("approval")) || !truthy(get(ev, "id")) || truthy(get(ev, "net")) || truthy(get(ev, "pairing")) {
        return None;
    }
    let mut c = json!({ "id": st(get(ev, "id"), 80), "text": st(get(ev, "text"), 2000) });
    if truthy(get(ev, "diff")) {
        c["diff"] = json!(st(get(ev, "diff"), 6000));
    }
    if let Some(ask) = get(ev, "ask").filter(|a| truthy(Some(a))) {
        if let Some(ch) = get(ask, "choices").and_then(Value::as_array) {
            c["ask"] = json!({ "question": st(get(ask, "question"), 300), "choices": ch.iter().take(6).map(|x| json!(st(Some(x), 120))).collect::<Vec<_>>() });
        }
    }
    if let Some(plan) = get(ev, "plan").and_then(Value::as_array) {
        c["plan"] = Value::Array(plan.iter().take(200).map(|r| {
            let text = match get(r, "text") {
                None | Some(Value::Null) => get(r, "label"),
                x => x,
            };
            json!({ "id": st(get(r, "id"), 80), "text": st(text, 300), "blocked": js::is_true(get(r, "blocked")) })
        }).collect());
    }
    if let Some(tg) = get(ev, "together").and_then(Value::as_array) {
        c["together"] = Value::Array(tg.iter().take(50).map(|t| {
            let n = js::number(get(t, "n"));
            let mut o = json!({ "n": if n.is_nan() || n == 0.0 { json!(0) } else { js::num(n) }, "text": st(get(t, "text"), 500) });
            if truthy(get(t, "command")) {
                o["command"] = json!(st(get(t, "command"), 500));
            }
            o
        }).collect());
    }
    if let Some(pc) = get(ev, "planCard").filter(|p| truthy(Some(p)) && (p.is_object() || p.is_array())) {
        let steps: Vec<Value> = js::concat_list(get(pc, "steps")).iter().take(30).map(|s| json!({ "text": st(get(s, "text"), 300), "ok": js::is_true(get(s, "ok")) })).collect();
        c["planCard"] = json!({ "goal": st(get(pc, "goal"), 300), "time": st(get(pc, "time"), 200), "steps": steps });
    }
    if let Some(sc) = get(ev, "sortCard").filter(|p| truthy(Some(p)) && (p.is_object() || p.is_array())) {
        let num = |v: Option<&Value>| {
            let n = js::number(v);
            if n.is_nan() || n == 0.0 {
                json!(0)
            } else {
                js::num(n)
            }
        };
        let batches: Vec<Value> = js::concat_list(get(sc, "batches")).iter().take(13).map(|b| {
            let items: Vec<Value> = js::concat_list(get(b, "items")).iter().take(100).map(|it| json!({ "id": num(get(it, "id")), "subject": st(get(it, "subject"), 120), "from": st(get(it, "from"), 40), "unread": js::is_true(get(it, "unread")), "danger": js::concat_list(get(it, "danger")).iter().take(6).map(|d| json!(st(Some(d), 200))).collect::<Vec<_>>() })).collect();
            json!({ "key": st(get(b, "key"), 10), "name": st(get(b, "name"), 60), "why": st(get(b, "why"), 200), "action": st(get(b, "action"), 12), "folder": st(get(b, "folder"), 80), "items": items })
        }).collect();
        let folders: Vec<Value> = js::concat_list(get(sc, "folders")).iter().take(80).map(|f| json!(st(Some(f), 80))).collect();
        let first: Vec<Value> = js::concat_list(get(sc, "replyFirst")).iter().take(8).map(|r| json!({ "id": num(get(r, "id")), "subject": st(get(r, "subject"), 120), "from": st(get(r, "from"), 40), "why": st(get(r, "why"), 120) })).collect();
        c["sortCard"] = json!({ "batches": batches, "folders": folders, "replyFirst": first });
    }
    if truthy(get(ev, "command")) {
        c["command"] = json!(st(get(ev, "command"), 1000));
        c["cwd"] = json!(st(get(ev, "cwd"), 300));
    }
    for k in ["where", "button", "kind"] {
        if truthy(get(ev, k)) {
            c[k] = json!(st(get(ev, k), 120));
        }
    }
    if truthy(get(ev, "allowAll")) {
        c["allowAll"] = json!(true);
    }
    if truthy(get(ev, "hand")) {
        c["hand"] = json!(true);
    }
    Some(c)
}

fn cards(b: &Brain) -> std::sync::MutexGuard<'_, CardMem> {
    b.net.cards.lock().unwrap_or_else(|e| e.into_inner())
}

fn drop_card(b: &Brain, id: &str) {
    let had = {
        let mut m = cards(b);
        let n = m.shown.len();
        m.shown.retain(|(i, _, _)| i != id);
        n != m.shown.len()
    };
    if had {
        broadcast(b, json!({ "type": "approval-result", "id": id, "net": true, "sessionId": "net:" }));
    }
}

/// This Bob's own OK cards still waiting (the desk's), each as another Bob would show it.
fn my_waiting(b: &Brain) -> Vec<Value> {
    b.agent.get().map(|d| d.waiting_cards()).unwrap_or_default()
}

/// GET /api/bob-net/cards: my own cards still waiting, for another Bob's minute-by-minute check.
pub fn get_cards(b: &Brain, c: &Call) -> Reply {
    if !c.remote {
        return Reply::err(403, FROM_BOBS);
    }
    let list: Vec<Value> = if cards_on(&b.cfg()) { my_waiting(b).iter().filter_map(card_for_net).collect() } else { vec![] };
    Reply::ok(json!({ "cards": list }))
}

/// POST /api/bob-net/cards: another of your Bobs shows a card here, or takes one down (NetCards.receive).
pub fn post_cards(b: &Brain, c: &Call) -> Reply {
    if !c.remote {
        return Reply::err(403, FROM_BOBS);
    }
    let bd = body(c);
    let bd = if bd.is_null() { json!({}) } else { bd };
    let cfg = net_cfg(b);
    let list = match lenders::bobs(&cfg, &lenders::home_now(b)) {
        Ok(l) => l,
        Err(why) => return Reply::err(501, why),
    };
    let Some(bob) = lenders::bob_from(b, &list, &c.peer, &st(get(&bd, "from"), 40)) else { return Reply::err(403, "Not one of my Bobs.") };
    if get(&bd, "action") == Some(&json!("clear")) {
        drop_card(b, &passcode_of(get(&bd, "id")));
        return Reply::ok(json!({ "ok": true }));
    }
    if get(&bd, "action") != Some(&json!("show")) {
        return Reply::err(400, "no");
    }
    let mut ev = get(&bd, "card").and_then(Value::as_object).cloned().unwrap_or_default();
    ev.insert("type".into(), json!("approval"));
    let Some(card) = card_for_net(&Value::Object(ev)) else { return Reply::err(400, "no card") };
    let id = js::string(Some(&card["id"]));
    let mine = my_waiting(b).iter().any(|w| w.get("id") == Some(&card["id"]));
    if mine && !cards(b).shown.iter().any(|(i, _, _)| *i == id) {
        return Reply::ok(json!({ "ok": true }));
    }
    let first = {
        let m = cards(b);
        (m.shown.len() >= 50).then(|| m.shown[0].0.clone())
    };
    if let Some(f) = first {
        drop_card(b, &f);
    }
    let from = st(get(&bd, "from"), 40);
    let from = if from.is_empty() { js::string_or_empty(get(&bob, "name")) } else { from };
    let address = addr_text(get(&bob, "address"));
    {
        let mut m = cards(b);
        match m.shown.iter_mut().find(|(i, _, _)| *i == id) {
            Some(s) => *s = (id.clone(), address.clone(), from.clone()),
            None => m.shown.push((id.clone(), address.clone(), from.clone())),
        }
    }
    let mut out = json!({ "type": "approval" });
    for (k, v) in card.as_object().cloned().unwrap_or_default() {
        out[k] = v;
    }
    out["sessionId"] = json!(format!("net:{address}"));
    out["net"] = json!({ "from": from });
    broadcast(b, out);
    Reply::ok(json!({ "ok": true }))
}

/// NetCards.counts: how many cards each Bob has waiting on you here.
pub fn card_counts(b: &Brain) -> Value {
    let mut out = Map::new();
    for (_, a, _) in cards(b).shown.iter() {
        let n = out.get(a).map_or(0.0, |v| js::number(Some(v)));
        out.insert(a.clone(), js::num(n + 1.0));
    }
    Value::Object(out)
}

// ---------------------------------------------------------------- Pass my Bob-Net along (bob-net-party.js)

/// Introductions this Bob was told to expect (address -> token, from, name, at), and the pairs it introduced.
#[derive(Default)]
pub struct IntroMem {
    pub expected: Vec<(String, String, String, String, f64)>,
    pub done: Vec<(String, Value)>,
    pub timer: u64,
}

fn intros(b: &Brain) -> std::sync::MutexGuard<'_, IntroMem> {
    b.net.intros.lock().unwrap_or_else(|e| e.into_inner())
}

fn intro_tidy(b: &Brain) {
    let now = js::now_ms();
    intros(b).expected.retain(|e| now - e.4 <= crate::pairing::ASK_FOR_MS);
}

/// bob-net-party.js clean.
fn party_clean(v: Option<&Value>) -> String {
    crate::pairing::clean(&passcode_of(v), 40)
}

/// POST /api/bob-net/introduce: another of your Bobs (signed in) introduces a third (Introductions.receive).
pub fn post_introduce(b: &Brain, c: &Call) -> Reply {
    if !c.remote {
        return Reply::err(403, FROM_BOBS);
    }
    let bd = body(c);
    let cfg = net_cfg(b);
    let r = |code: u16, v: Value| Reply::json(code, v);
    if !js::is_true(js::at(&cfg, &["share", "passAlong"])) || !door_open(&cfg) {
        return r(409, json!({ "busy": "off" }));
    }
    if bd.is_null() || js::number(get(&bd, "pair")) != PAIR {
        return r(400, json!({ "error": "Different Bob-Net pairing. Update both Bobs." }));
    }
    let token = passcode_of(get(&bd, "token"));
    if !(token.len() == 32 && token.bytes().all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x))) {
        return r(400, json!({ "error": "no token" }));
    }
    let about = get(&bd, "bob").cloned().unwrap_or(Value::Null);
    let Some(address) = lenders::clean_bob_address(&cfg, &passcode_of(get(&about, "address")), &lenders::home_now(b)) else { return r(400, json!({ "error": "That isn't an address I can use." })) };
    let ip = c.peer.strip_prefix("::ffff:").unwrap_or(&c.peer).to_string();
    if address.split(':').next() == Some(ip.as_str()) {
        return r(400, json!({ "error": "That's you." }));
    }
    let role = if get(&bd, "role") == Some(&json!("ask")) { "ask" } else { "expect" };
    let from = party_clean(get(&bd, "from"));
    let from = if from.is_empty() { ip.clone() } else { from };
    let name = party_clean(get(&about, "name"));
    let name = if name.is_empty() { address.split(':').next().unwrap_or("").to_string() } else { name };
    intro_tidy(b);
    let known = js::at(&cfg, &["share", "borrow", "bobs"]).and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| get(x, "address") == Some(&json!(address))));
    if role == "expect" || !known {
        let mut m = intros(b);
        m.expected.retain(|e| e.0 != address);
        m.expected.push((address.clone(), token.clone(), from.clone(), name.clone(), js::now_ms()));
    }
    if known {
        return r(200, json!({ "code": 200, "ok": true, "already": true }));
    }
    log(b, "bob-net", &format!("{from} introduced {name}{}", if role == "ask" { "; pairing with him" } else { "" }));
    if role == "ask" {
        let twin = b.twin();
        let (a, t, f) = (address.clone(), token.clone(), from.clone());
        let _ = std::thread::Builder::new().name("bob-net-introduced".into()).spawn(move || {
            crate::pairing::pair_with(&twin, &a, Some(&t), &f);
        });
        return r(200, json!({ "code": 200, "ok": true, "asking": true }));
    }
    r(200, json!({ "code": 200, "ok": true, "expecting": true }))
}

/// Introductions.vouched: who vouched for this address with this token (once), or ''.
pub fn vouched(b: &Brain, address: &str, token: &Value) -> String {
    intro_tidy(b);
    let t = passcode_of(Some(token));
    let mut m = intros(b);
    let Some(i) = m.expected.iter().position(|e| e.0 == address) else { return String::new() };
    if m.expected[i].1 != t {
        return String::new();
    }
    m.expected.remove(i).2
}

/// Introductions.view: what came of each introduction this Bob made, newest first, twelve at most.
pub fn intro_view(b: &Brain) -> Value {
    let mut d: Vec<Value> = intros(b).done.iter().map(|(_, v)| v.clone()).collect();
    d.sort_by(|x, y| js::number(y.get("at")).partial_cmp(&js::number(x.get("at"))).unwrap_or(std::cmp::Ordering::Equal));
    Value::Array(d.into_iter().take(12).map(|v| json!({ "a": v["a"], "b": v["b"], "state": v["state"], "who": v["who"], "at": v["at"] })).collect())
}

/// Introductions.soon: run the introducer once after `ms` (a later call puts it off again).
pub fn intro_soon(b: &Brain, ms: u64) {
    let n = {
        let mut m = intros(b);
        m.timer += 1;
        m.timer
    };
    let twin = b.twin();
    let _ = std::thread::Builder::new().name("bob-net-introduce".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        if intros(&twin).timer == n {
            intro_run(&twin);
        }
    });
}

fn device_of(b: &Brain, bob: &Value) -> String {
    lenders::state_of(b, &addr_text(get(bob, "address"))).and_then(|s| s.get("device").cloned()).map(|d| passcode_of(Some(&d))).unwrap_or_default()
}

/// Introductions.run: this Bob introduces each pair of its Bobs (both with Pass my Bob-Net along on); again after an
/// hour when it didn't take, after a day when it did.
pub fn intro_run(b: &Brain) {
    let cfg = net_cfg(b);
    if !js::is_true(js::at(&cfg, &["share", "passAlong"])) {
        return;
    }
    let Ok(list) = lenders::bobs(&cfg, &lenders::home_now(b)) else { return };
    if list.len() < 2 {
        return;
    }
    lenders::hello_all(b, &list, false);
    for i in 0..list.len() {
        for j in i + 1..list.len() {
            let mut k = [addr_text(get(&list[i], "address")), addr_text(get(&list[j], "address"))];
            k.sort();
            let key = k.join("|");
            let d = intros(b).done.iter().find(|(x, _)| *x == key).map(|(_, v)| v.clone());
            if let Some(d) = d {
                let st = passcode_of(d.get("state"));
                let wait = if st == "introduced" || st == "already" { 86400000.0 } else { 3600000.0 };
                if js::now_ms() - js::number(d.get("at")) < wait {
                    continue;
                }
            }
            introduce(b, &list[i], &list[j], &key);
        }
    }
}

fn introduce(b: &Brain, a: &Value, c: &Value, key: &str) {
    let (asker, other) = if device_of(b, a) == "phone" && device_of(b, c) != "phone" { (c, a) } else { (a, c) };
    let token = crate::crypto::random_hex(16);
    let me = crate::net_here::my_name(&b.machine);
    let tell = |to: &Value, role: &str, about: &Value| -> &'static str {
        let body = json!({ "pair": 1, "token": token, "role": role, "from": me, "bob": { "name": get(about, "name"), "address": get(about, "address"), "device": device_of(b, about) } });
        match lenders::call(b, to, "/api/bob-net/introduce", "POST", Some(&body), 4000) {
            Err(_) => "quiet",
            Ok(r) => {
                let (status, ok) = (r.status(), r.ok());
                let j = r.json();
                match status {
                    409 => "off",
                    404 => "old",
                    _ if !ok => "no",
                    _ if truthy(get(&j, "already")) => "already",
                    _ => "ok",
                }
            }
        }
    };
    let rec = |state: &str, who: Option<&Value>| {
        let (an, on) = (js::string_or_empty(get(asker, "name")), js::string_or_empty(get(other, "name")));
        let w = who.map(|w| js::string_or_empty(get(w, "name"))).unwrap_or_default();
        let v = json!({ "at": js::num(js::now_ms()), "state": state, "a": an, "b": on, "who": w, "why": "" });
        {
            let mut m = intros(b);
            m.done.retain(|(k, _)| k != key);
            m.done.push((key.to_string(), v));
        }
        let tail = if who.is_some() { format!(" ({w})") } else { String::new() };
        log(b, "bob-net", &format!("introducing {an} to {on}: {state}{tail}"));
    };
    let first = tell(other, "expect", asker);
    if matches!(first, "off" | "old" | "quiet" | "no") {
        return rec(first, Some(other));
    }
    let second = tell(asker, "ask", other);
    if matches!(second, "off" | "old" | "quiet" | "no") {
        return rec(second, Some(asker));
    }
    rec(if second == "already" && first == "already" { "already" } else { "introduced" }, None);
}

// ---------------------------------------------------------------- the doors other Bobs use that need the engine

/// share-brains.js lendOn and doorOpen-based refusals: why this Bob won't lend, take a job or a check, read from
/// the settings alone ('' when only the engine and the chat desk can tell).
fn off_why(cfg: &Value, switch: &str) -> &'static str {
    if !(js::is_true(js::at(cfg, &["share", switch])) && door_open(cfg)) {
        return "off";
    }
    ""
}

/// POST /api/lend/chat: think one reply for another Bob. Node's refusal when lending is off; thinking itself needs
/// the engine (not ported yet).
pub fn post_lend_chat(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = net_cfg(b);
    let checking = get(&bd, "kind") == Some(&json!("check"));
    let review = get(&bd, "want") == Some(&json!("review")) || checking;
    let switch = if checking { "lendChecks" } else if review { "takeJobs" } else { "lend" };
    if off_why(&cfg, switch) == "off" {
        return Reply::bytes_with_head(409, "application/json", crate::saving::compact(&json!({ "busy": "off" })).into_bytes(), &[]);
    }
    Reply::err(501, "not ported yet: thinking a reply for another Bob (it needs Bob's engine and the chat desk)")
}

/// POST /api/guest/jobs (and its /events, /approve, /stop, /file): a whole job from another of your Bobs. Node's
/// refusal while Accept jobs is off; taking one needs the chat desk (not ported yet).
pub fn guest_jobs(b: &Brain, c: &Call) -> Reply {
    if c.path == "/api/guest/jobs" && c.method == "POST" {
        let bd = body(c);
        let cfg = net_cfg(b);
        if js::is_true(js::at(&cfg, &["share", "takeJobs"])) && door_open(&cfg) {
            return Reply::err(501, "not ported yet: a whole job from another Bob (it needs the chat desk and the game check)");
        }
        let keep_only = get(&bd, "need") == Some(&json!("chat")) && get(&bd, "answer") == Some(&json!(false));
        if !keep_only {
            return Reply::err(501, "not ported yet: the game check before a job from another Bob (it reads the graphics card)");
        }
        return Reply::json(409, json!({ "busy": "off" }));
    }
    let rest = c.path.strip_prefix("/api/guest/jobs/").unwrap_or("");
    let ok_id = |s: &str| s.len() == 36 && s.bytes().all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x) || x == b'-');
    let Some((id, what)) = rest.split_once('/') else { return Reply::err(404, "not found") };
    if !ok_id(id) || !["events", "approve", "stop", "file"].contains(&what) {
        return Reply::err(404, "not found");
    }
    match (what, c.method.as_str()) {
        // Rust takes no job from another Bob, so none of its ids is known here.
        ("approve", "POST") => Reply::json(404, json!({ "ok": true })),
        ("stop", "POST") => Reply::ok(json!({ "stopped": false })),
        ("file", "GET") => Reply::err(404, "not found"),
        ("events", "GET") => Reply::err(501, "not ported yet: a guest job's events (Rust takes no job from another Bob)"),
        _ => Reply::err(405, "no"),
    }
}

/// POST /api/lend/card: lend this graphics card to another of your Bobs (share-card.js lendCardRoute). Keep and close
/// answer as Node's lender does when nothing is lent; opening a lend starts the card server (not ported yet).
pub fn post_lend_card(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let action = get(&bd, "action").and_then(Value::as_str).filter(|a| ["open", "keep", "close"].contains(a)).unwrap_or("");
    if action == "open" {
        return Reply::err(501, "not ported yet: lending this graphics card (the game check and the card server)");
    }
    match action {
        "" => Reply::err(400, "no"),
        "keep" => Reply::ok(json!({ "ok": false })),
        _ => {
            let _ = b;
            Reply::ok(json!({ "ok": true }))
        }
    }
}

/// /api/bob-net/files/* (from another Bob) and /api/net-files/* (this window): Bob-Net file sharing and Brain
/// Copying. Node's door refusals and "Files and brains" off; the copies themselves are not ported yet.
pub fn net_files(b: &Brain, c: &Call) -> Reply {
    if c.path.starts_with("/api/bob-net/files/") {
        if !c.remote {
            return Reply::err(403, FROM_BOBS);
        }
        let p = c.path.as_str();
        if c.method == "GET" && (p == "/api/bob-net/files/get" || p == "/api/bob-net/files/hash") {
            return Reply::err(501, "not ported yet: handing a file to another Bob (Rust offers none)");
        }
        if c.method != "POST" {
            return Reply::err(404, "not found");
        }
        if p == "/api/bob-net/files/offer" || p == "/api/bob-net/files/offer-folder" {
            if !js::is_true(get(&b.cfg(), "netFiles")) {
                return Reply::json(409, json!({ "error": "That Bob isn't taking files or brains. On that replicant matrix: Settings, Bob-Net, Files and brains.", "off": true }));
            }
            return Reply::err(501, "not ported yet: taking files or a brain from another Bob");
        }
        if p == "/api/bob-net/files/said" || p == "/api/bob-net/files/stop" {
            return Reply::err(501, "not ported yet: a copy between Bobs (Rust holds none)");
        }
        return Reply::err(404, "not found");
    }
    if !c.local {
        return Reply::err(403, "Files and brains can only be sent from this replicant matrix itself.");
    }
    if c.path == "/api/net-files" && c.method == "GET" {
        return Reply::err(501, "not ported yet: the Files and brains list (it needs the brain list and the copies under way)");
    }
    if c.method != "POST" {
        return Reply::err(404, "not found");
    }
    match c.path.as_str() {
        "/api/net-files/pick" | "/api/net-files/send" | "/api/net-files/answer" | "/api/net-files/resume" | "/api/net-files/forget" | "/api/net-files/stop" => Reply::err(501, "not ported yet: sending files and brains to another Bob"),
        _ => Reply::err(404, "not found"),
    }
}

/// share-brains.js homeOn, for the reads.
pub fn home_net_on(cfg: &Value) -> bool {
    home_on(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_is_cleaned_as_node_cleans_it() {
        let cfg = json!({ "share": { "lend": true, "scutMbps": 77, "borrow": { "bobs": [{ "name": "Den", "address": "100.64.0.9:7777", "passcode": "made-up-1" }] } } });
        let s = clean_share_patch(&cfg, &json!({ "takeJobs": true, "when": "always", "jobPick": { "rules": ["fastest"] } }), &[]).unwrap();
        assert_eq!(s, json!({ "lend": true, "takeJobs": true, "passAlong": false, "lendCard": false, "lendFreesOwn": false, "lendChecks": false, "cardsEverywhere": false, "homeNet": true, "scut": false, "scutMbps": 400, "scutSeal": true, "linkDebug": false, "spread": "off",
            "borrow": { "on": false, "jobs": false, "checks": false, "when": "always", "bobs": [{ "name": "Den", "address": "100.64.0.9:7777", "passcode": "made-up-1" }], "pick": { "rules": ["fastest"], "homeOnly": false, "computersOnly": false, "maxQueue": 0, "first": {} } } }));
        assert_eq!(clean_share_patch(&cfg, &json!({ "mode": "x" }), &[]), Err("Pick More Bobs or Bigger Bobs.".into()));
        assert_eq!(clean_share_patch(&json!({}), &json!({ "borrow": true }), &[]), Err("Add one of your other Bobs first.".into()));
        assert_eq!(clean_share_patch(&cfg, &json!({ "addBob": { "address": "100.64.0.5", "passcode": "short" } }), &[]), Err("Type that Bob's passcode (at least 6 characters).".into()));
        // The same Bob under his home address keeps his Tailscale one as `ts`, and his passcode.
        let home = vec![Nic::new("eth0", "192.168.1.20", "255.255.255.0")];
        let cfg2 = json!({ "share": { "borrow": { "bobs": [{ "name": "Den", "address": "100.64.0.9:7777", "home": "192.168.1.30:7777", "passcode": "made-up-1" }] } } });
        let s = clean_share_patch(&cfg2, &json!({ "addBob": { "address": "192.168.1.30:7777", "name": "" } }), &home).unwrap();
        assert_eq!(s["borrow"]["bobs"], json!([{ "name": "192", "address": "192.168.1.30:7777", "passcode": "made-up-1", "ts": "100.64.0.9:7777" }]));
        let s = clean_share_patch(&cfg, &json!({ "removeBob": "http://100.64.0.9" }), &[]).unwrap();
        assert_eq!(s["borrow"]["bobs"], json!([]));
    }

    #[test]
    fn cards_travel_with_their_plain_parts_only() {
        let c = card_for_net(&json!({ "type": "approval", "id": "c1", "text": "Run it?", "command": "ls", "allowAll": 1, "secret": "x", "ask": { "question": "Which?", "choices": ["a", 2] } })).unwrap();
        assert_eq!(c, json!({ "id": "c1", "text": "Run it?", "ask": { "question": "Which?", "choices": ["a", "2"] }, "command": "ls", "cwd": "", "allowAll": true }));
        assert!(card_for_net(&json!({ "type": "approval", "id": "c1", "net": { "from": "x" } })).is_none());
        assert!(card_for_net(&json!({ "type": "approval", "id": "c1", "pairing": true })).is_none());
    }

    #[test]
    fn carried_messages_are_words_only() {
        let m = carry_messages(&[json!({ "role": "user", "text": " hi\u{1} ", "content": "[note] hi" }), json!({ "role": "assistant", "content": "", "tool_calls": [] }), json!({ "role": "tool", "content": "x" }), json!(null), json!({ "role": "assistant", "content": "hello" })]);
        assert_eq!(m, vec![json!({ "role": "user", "content": "hi" }), json!({ "role": "assistant", "content": "hello" })]);
    }
}
