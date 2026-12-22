// The bots' settings pages: GET and POST /api/telegram, /api/discord, and /api/rooms/discord (the requests room). Only
// from this computer: the pairing codes, tokens and switches never go to another device. A token is kept in the locked
// store and never sent back.

use super::discord::{self, is_id};
use super::{discord_mod, telegram, Set};
use crate::settings_write::privacy_stop;
use crate::{js, Brain, Call, Reply};
use serde_json::{json, Value};

const GONE: &str = "That one is gone.";

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn log(set: &Set, t: &str) {
    set.host.log("settings", &format!("{t} (your click)"));
}

/// Switching a bot on sends messages through its company: its privacy card comes first. A Telegram token turns it on.
fn first_card(c: &Call, id: &'static str, b: &Value, cfg: &Value) -> Option<Reply> {
    let token = id == "telegram" && b["token"].as_str().is_some_and(|t| telegram::token_ok(js::trim(t)));
    if (b["enabled"] != true && !token) || cfg[id]["enabled"] == true {
        return None;
    }
    let ok: Vec<&str> = c.privacy_ok.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
    privacy_stop(vec![id], &ok)
}

fn changed(p: &Value) -> String {
    p.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
}

// ---------------------------------------------------------------- Telegram

pub fn get_telegram(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Telegram can only be set up on this computer itself.");
    }
    let t = &b.bots.of(b).telegram;
    t.sync();
    Reply::ok(t.view())
}

pub fn post_telegram(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Telegram can only be set up on this computer itself.");
    }
    let (set, bd) = (b.bots.of(b), body(c));
    if let Some(stop) = first_card(c, "telegram", &bd, &b.cfg()) {
        return stop;
    }
    match save_telegram(set, &bd) {
        Ok(()) => {
            set.telegram.sync();
            Reply::ok(set.telegram.view())
        }
        Err(e) => Reply::err(400, &e),
    }
}

fn save_telegram(set: &Set, b: &Value) -> Result<(), String> {
    let (h, t) = (&set.host, &set.telegram);
    if js::truthy(b.get("forget")) {
        h.save("telegram", &json!({ "ownerId": null, "ownerName": null, "chatId": null, "ownerUser": null }))?;
        t.drop_code();
        log(set, "Telegram account forgotten");
    }
    if b.get("owner").is_some() {
        let o = telegram::owner_patch(&js::string_or_empty(b.get("owner"))).ok_or("Type your Telegram user ID (only digits) or your @username.")?;
        h.save("telegram", &o)?;
        t.drop_code();
        log(set, "Telegram account set by hand");
    }
    // Pasting the token turns it on (past the privacy card). An empty one takes it away.
    if let Some(k) = b["token"].as_str().map(js::trim) {
        if !k.is_empty() && !telegram::token_ok(k) {
            return Err("That doesn't look like a Telegram bot token. Copy the whole token @BotFather gave you (digits, a colon, then letters).".into());
        }
        h.save_token(telegram::TOKEN_ENV, k)?;
        if !k.is_empty() {
            h.save("telegram", &json!({ "enabled": true }))?;
        }
        t.stop(if k.is_empty() { "no token" } else { "starting" });
        log(set, if k.is_empty() { "Telegram bot token removed" } else { "Telegram bot token saved (locked)" });
    }
    if js::truthy(b.get("newCode")) {
        t.new_code();
    }
    let mut p = json!({});
    for k in ["enabled", "approve", "pictures"] {
        if let Some(v) = b.get(k) {
            p[k] = json!(*v == true);
        }
    }
    if p.as_object().is_some_and(|o| !o.is_empty()) {
        h.save("telegram", &p)?;
        log(set, &format!("Telegram: {} changed", changed(&p)));
    }
    Ok(())
}

// ---------------------------------------------------------------- Discord

pub fn get_discord(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Discord can only be set up on this computer itself.");
    }
    let d = &b.bots.of(b).discord;
    d.sync();
    Reply::ok(d.view())
}

pub fn post_discord(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Discord can only be set up on this computer itself.");
    }
    let (set, bd) = (b.bots.of(b), body(c));
    if let Some(stop) = first_card(c, "discord", &bd, &b.cfg()) {
        return stop;
    }
    match save_discord(set, &bd) {
        Ok(()) => {
            set.discord.sync();
            Reply::ok(set.discord.view())
        }
        Err((code, e)) => Reply::err(code, &e),
    }
}

fn save_discord(set: &Set, b: &Value) -> Result<(), (u16, String)> {
    let (h, d) = (&set.host, &set.discord);
    let bad = |e: String| (400, e);
    if js::truthy(b.get("forget")) {
        h.save("discord", &json!({ "ownerId": null, "ownerName": null, "dmChannel": null })).map_err(bad)?;
        d.drop_code();
        log(set, "Discord account forgotten");
    }
    if js::truthy(b.get("newCode")) {
        d.new_code();
    }
    if b.get("owner").is_some() {
        let id = js::string_or_empty(b.get("owner")).trim().to_string();
        if !is_id(&id) {
            return Err(bad("Type your Discord user ID: only digits. In Discord, turn on Developer Mode, then right-click your name and choose Copy User ID.".into()));
        }
        h.save("discord", &json!({ "ownerId": id, "ownerName": format!("user {id}"), "dmChannel": null })).map_err(bad)?;
        d.drop_code();
        log(set, "Discord account set by hand");
    }
    if let Some(k) = b["token"].as_str() {
        if k.trim().is_empty() {
            h.save_token(discord::TOKEN_ENV, "").map_err(bad)?;
            d.stop("no token");
            log(set, "Discord bot token removed");
        } else {
            d.save_token(k).map_err(bad)?;
            log(set, "Discord bot token saved (locked)");
        }
    }
    if b["mod"].is_object() {
        let p = discord_mod::clean_patch(&b["mod"]);
        if p.as_object().is_some_and(|o| !o.is_empty()) {
            let mut all = h.cfg().pointer("/discord/mod").filter(|m| m.is_object()).cloned().unwrap_or_else(|| json!({}));
            for (k, v) in p.as_object().into_iter().flatten() {
                all[k.as_str()] = v.clone();
            }
            h.save("discord", &json!({ "mod": all })).map_err(bad)?;
            log(set, &format!("Discord Keep order: {} changed", changed(&p)));
        }
    }
    let said = |e: String| (409, if e == "not found" { GONE.to_string() } else if e.starts_with("already") { format!("That one is {e}.") } else { format!("It didn't work: {e}.") });
    let id = |v: &Value| js::string_or_empty(v.get("id"));
    if b["modAnswer"].is_object() {
        d.order_answer(&id(&b["modAnswer"]), b["modAnswer"]["ok"] == true, "you, in Settings").map_err(said)?;
    }
    if b["modFlag"].is_object() {
        d.order_settle(&id(&b["modFlag"]), b["modFlag"]["remove"] == true, "you, in Settings").map_err(said)?;
    }
    let p = discord::clean_patch(b, &h.cfg());
    if p["showChannel"] == false {
        d.forget_heard(); // off takes the channel talk away too
    }
    if p.as_object().is_some_and(|o| !o.is_empty()) {
        h.save("discord", &p).map_err(bad)?;
        log(set, &format!("Discord: {} changed", changed(&p)));
    }
    Ok(())
}

// ---------------------------------------------------------------- the requests room

pub fn get_room(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Discord requests can only be answered on this computer itself.");
    }
    Reply::ok(b.bots.of(b).discord.room_view())
}

pub fn post_room(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Discord requests can only be answered on this computer itself.");
    }
    let (set, bd) = (b.bots.of(b), body(c));
    let d = &set.discord;
    if bd["clear"] == true {
        d.clear_room();
        log(set, "Discord chat emptied");
    } else if bd["say"].is_object() {
        if let Err((code, e)) = d.say_in(&js::string_or_empty(bd["say"].get("where")), &js::string_or_empty(bd["say"].get("text"))) {
            return Reply::err(code, e);
        }
    } else if let Err(e) = d.answer(&js::string_or_empty(bd.get("id")), bd["ok"] == true) {
        return Reply::err(409, &if e == "not found" { "That request is gone.".to_string() } else { format!("That one is {e}.") });
    }
    Reply::ok(d.room_view())
}

#[cfg(test)]
mod tests {
    use super::super::{testing::Fake, Host};
    use super::*;

    fn set(cfg: Value) -> (Set, std::sync::Arc<Fake>) {
        let h = Fake::new(cfg, &[]);
        let host: std::sync::Arc<dyn Host> = h.clone();
        (Set { telegram: telegram::Telegram::new(host.clone()), discord: discord::Discord::new(host.clone(), None), host }, h)
    }

    #[test]
    fn a_pasted_token_is_kept_locked_and_never_in_the_settings() {
        let (s, h) = set(json!({}));
        let t = "123456:abcdefghijABCDEFGHIJabcdefghijABCDE";
        assert!(save_telegram(&s, &json!({ "token": "nonsense" })).is_err());
        save_telegram(&s, &json!({ "token": t })).unwrap();
        assert_eq!((h.token(telegram::TOKEN_ENV).as_str(), h.cfg()), (t, json!({ "telegram": { "enabled": true } })));
        assert!(!h.logged().contains(t));
        save_telegram(&s, &json!({ "token": "" })).unwrap();
        assert_eq!(h.token(telegram::TOKEN_ENV), "");
        let k = "abcdefghijabcdefghijabcd.abcdef.abcdefghijabcdefghijabcdefg";
        save_discord(&s, &json!({ "token": k, "enabled": true })).unwrap();
        assert!(!h.cfg().to_string().contains(k) && !s.discord.view().to_string().contains(k) && !h.logged().contains(k));
    }

    #[test]
    fn keep_orders_settings_are_laid_over_what_is_there() {
        let (s, h) = set(json!({ "discord": { "mod": { "words": ["x"], "kickAt": 9 } } }));
        save_discord(&s, &json!({ "mod": { "kickAt": 3, "bad": 1 }, "wake": "ok computer*" })).unwrap();
        assert_eq!(h.cfg()["discord"], json!({ "mod": { "words": ["x"], "kickAt": 3 }, "wake": "ok computer*" }));
        assert_eq!(save_discord(&s, &json!({ "modAnswer": { "id": "zz", "ok": true } })).unwrap_err(), (409, GONE.to_string()));
        assert_eq!(save_discord(&s, &json!({ "owner": "me" })).unwrap_err().0, 400);
    }

    #[test]
    fn only_this_computer_and_only_past_the_privacy_card() {
        let dir = std::env::temp_dir().join(format!("ls-bot-routes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let b = Brain::with_machine(crate::Home::new(dir.join("config.json"), Some(dir.clone()), &Value::Null), crate::Machine::test());
        for f in [get_telegram, post_telegram, get_discord, post_discord, get_room, post_room] {
            assert_eq!(f(&b, &Call { local: false, ..Call::post("/api/x", json!({})) }).status, 403);
        }
        for (id, f) in [("telegram", post_telegram as fn(&Brain, &Call) -> Reply), ("discord", post_discord)] {
            let r = f(&b, &Call::post("/api/x", json!({ "enabled": true })));
            assert_eq!((r.status, r.body["privacy"][0]["id"].as_str()), (428, Some(id)));
            assert!(r.body["privacy"][0]["sends"].is_string());
            let r = f(&b, &Call { privacy_ok: id.into(), ..Call::post("/api/x", json!({ "enabled": true })) });
            assert_eq!((r.status, r.body["enabled"].clone(), r.body["status"].clone()), (200, json!(true), json!("no token")));
        }
        let off = Brain::with_machine(crate::Home::new(dir.join("other.json"), Some(dir.clone()), &Value::Null), crate::Machine::test());
        let r = post_telegram(&off, &Call::post("/api/x", json!({ "token": "123456:abcdefghijABCDEFGHIJabcdefghijABCDE" })));
        assert_eq!((r.status, off.cfg()["telegram"]["enabled"] == true), (428, false), "a token turns the bot on, so the card comes first");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
