//! Auto session (auto-session.js): with the setting on (the default), the brain changes session itself through
//! pick_session when a job would clearly go better in another one, and goes back to Normal, the lightest session, once
//! it has been quiet a while. A switch happens between jobs, never under one: the turn ends with a plain line, the
//! session changes, and the same request runs again in the new session with a hidden note saying so (live.rs
//! `run_job`, flow.rs `run_on`).
//!
//! Gaming is the exception: a quiet desk never leaves Gaming while something else (a game) works the graphics card,
//! which it reads itself through nvidia-smi (gaming-card.js readCard). It goes into Gaming when it is quiet and the
//! card is busy with someone else's work.
//!
//! Lightsmith's differences: the switch lines have no session icons (no emoji), and Qwen brains still don't get the
//! tool, as in Bob (tools.rs `tool_set`).

use serde_json::{json, Value};
use std::time::Duration;

/// auto-session.js autoSessionOn: on unless switched off.
pub fn on(cfg: &Value) -> bool {
    cfg.get("autoSession") != Some(&Value::Bool(false))
}

/// The ids the tool takes, and the session each one is (Gaming is "light" inside).
const PICK_IDS: &[(&str, &str)] = &[("normal", "normal"), ("art", "art"), ("coding", "coding"), ("office", "office"), ("gaming", "light")];

/// auto-session.js pickId.
pub fn pick_id(x: &str) -> Option<&'static str> {
    let k = x.trim().to_lowercase();
    PICK_IDS.iter().find(|(a, _)| *a == k).map(|(_, id)| *id)
}

/// A session's label (sessions.js SESSIONS[id].label), or None for no such session.
pub fn label(id: &str) -> Option<String> {
    crate::config::tables()["sessions"].get(id).and_then(|s| s.get("label")).and_then(Value::as_str).map(str::to_string)
}

fn now_id(cfg: &Value) -> String {
    crate::status::current_session(cfg)["id"].as_str().unwrap_or("normal").to_string()
}

fn now_label(cfg: &Value) -> String {
    crate::status::current_session(cfg)["label"].as_str().unwrap_or("Normal").to_string()
}

/// auto-session.js ART_ASK: Art is only for asks about pictures, clips, music and sound.
const ART_ASK: &str = r"\b(?:pic|pics|picture|image|photo|draw|drawing|paint|painting|sketch|art|artwork|logo|icon|avatar|wallpaper|poster|illustrat\w*|render\w*|video|clip|animat\w*|music|song|tune|melody|beat|sound|sfx|jingle|3d)s?\b";

/// What decide_pick looks at besides the settings and the call.
#[derive(Debug, Clone, Default)]
pub struct PickCase {
    /// The job's text (ctx.job.text).
    pub job_text: String,
    /// How many pictures came with the job (ctx.job.refs).
    pub refs: usize,
    /// The job already ran again after a switch (job.switchedTo).
    pub switched_already: bool,
    /// Something else runs in another lane (brain.turns.size > 1).
    pub others_running: bool,
    /// cardBusy of a reading of the graphics card: Some(true) when something else works it hard. Only read when
    /// leaving Gaming.
    pub card_busy: Option<bool>,
}

/// What the tool answers, and the session to switch to (with its why) when it switches.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub text: String,
    pub switch_to: Option<(String, String)>,
}

fn said(text: impl Into<String>) -> Pick {
    Pick { text: text.into(), switch_to: None }
}

/// auto-session.js decidePick. `card` reads the graphics card when it is needed (leaving Gaming).
pub fn decide_pick(cfg: &Value, args: &Value, case: &PickCase, card: &dyn Fn() -> Option<bool>) -> Pick {
    let who = super::who(cfg);
    if !on(cfg) {
        return said(format!("Error: \"Auto session\" is off, so only {who} changes the session."));
    }
    let asked = args.get("session").map(|v| crate::js::string(Some(v))).filter(|s| s != "undefined" && s != "null").unwrap_or_default();
    let Some(id) = pick_id(&asked).filter(|id| label(id).is_some()) else {
        return said("Error: pick normal, art, coding, office or gaming.");
    };
    let (now, now_label) = (now_id(cfg), now_label(cfg));
    if cfg.get("gamingLock") == Some(&Value::Bool(true)) && id != "light" {
        return said(format!("{who} locked Gaming with the Gaming button, so you stay in Gaming until they turn it off. Card jobs wait in Tasks. Do what you can here, and say so in a line."));
    }
    if now == id {
        return said(format!("You're already in the {now_label} session. Carry on with the job."));
    }
    if case.switched_already {
        return said(format!("You've just switched to the {now_label} session for this. Do the job here; don't switch again."));
    }
    if case.others_running {
        return said(format!("Something else is still running, so stay in the {now_label} session for now and do the job here."));
    }
    if now == "light" && card() == Some(true) {
        return said(format!("Something (likely {who}'s game) is using the graphics card, so you stay in Gaming. Card jobs wait in Tasks and run by themselves once it's free. Do what you can here, and say so in a line."));
    }
    if id == "art" && !super::jsre::test(ART_ASK, "i", &case.job_text) && case.refs == 0 {
        return said(format!("Stay in the {now_label} session: Art is only for pictures, clips, music and sound. Do the job here."));
    }
    let why = crate::js::slice(crate::js::trim(&super::jsre::replace(r"\s+", "g", &crate::js::string_or_empty(args.get("why")), " ")), 80).to_string();
    let to = label(id).unwrap_or_default();
    Pick { text: format!("Switching to the {to} session{}.", if why.is_empty() { String::new() } else { format!(" {why}") }), switch_to: Some((id.to_string(), why)) }
}

/// auto-session.js switchLine, without the session's icon (Lightsmith has no emoji). `by` is "bob" or "idle".
pub fn switch_line(id: &str, why: &str, by: &str) -> String {
    let Some(l) = label(id) else { return String::new() };
    if by == "idle" && id == "light" {
        return "Something's using the graphics card, so I've gone into the Gaming session to stay out of its way.".into();
    }
    if by == "idle" {
        return format!("Back to the {l} session, the lightest one.");
    }
    format!("Switching to the {l} session{}.", if why.is_empty() { String::new() } else { format!(" {why}") })
}

/// auto-session.js switchedNote: what the job carries when it runs again in the new session (hidden from the chat).
pub fn switched_note(id: &str) -> String {
    format!("[Bob note, not from the user: you switched to the {} session for this. Now do what they asked; don't switch again.]", label(id).unwrap_or_else(|| id.to_string()))
}

/// auto-session.js autoSessionPrompt: the line in the front desk's instructions while the setting is on.
pub fn prompt_line(cfg: &Value) -> String {
    if !on(cfg) {
        return String::new();
    }
    format!("\n\nYou pick your own session (pick_session). You're in the {} session now. Switch only when the work clearly fits another one better; small talk and quick questions stay put.", now_label(cfg))
}

/// auto-session.js CARD_OTHERS_PCT: at or above this the card is busy with something else.
pub const CARD_OTHERS_PCT: f64 = 30.0;

/// gaming-card.js readCard: (utilization %, free MB) of the first card from nvidia-smi, or None when it can't be read.
pub fn read_card(out: &dyn crate::outside::Outside) -> Option<(f64, f64)> {
    let args: Vec<String> = ["--query-gpu=utilization.gpu,memory.free", "--format=csv,noheader,nounits"].iter().map(|s| s.to_string()).collect();
    let text = out.run("nvidia-smi", &args, Duration::from_secs(3))?;
    parse_card(&text)
}

/// The first line of nvidia-smi's answer as (utilization, free MB).
pub fn parse_card(text: &str) -> Option<(f64, f64)> {
    let first = text.split('\n').next()?.trim_end_matches('\r');
    let mut parts = first.split(',').map(|x| x.trim().parse::<f64>().ok());
    let util = parts.next().flatten()?;
    let free = parts.next().flatten()?;
    Some((util, free))
}

/// auto-session.js cardBusy.
pub fn card_busy(card: Option<(f64, f64)>) -> Option<bool> {
    card.map(|(util, _)| util >= CARD_OTHERS_PCT)
}

/// auto-session.js idleSession: where a quiet desk goes. Gaming while something else uses the card, otherwise
/// Normal; None to stay put. A card that can't be read: Normal, except that Gaming isn't left then.
pub fn idle_session(cfg: &Value, busy: Option<bool>, stay: bool) -> Option<&'static str> {
    if !on(cfg) || cfg.get("gamingLock") == Some(&Value::Bool(true)) {
        return None;
    }
    let id = now_id(cfg);
    let want = match busy {
        Some(true) => "light",
        Some(false) => "normal",
        None if stay => return None,
        None if id == "light" => "light",
        None => "normal",
    };
    (want != id).then_some(want)
}

/// brain-loading.js autoSwitch's save: the session, picked by Bob (the picker's label says so). Returns the session
/// view for the "session" event.
pub fn save_pick(home: &crate::Home, machine: &crate::Machine, id: &str) -> std::io::Result<Value> {
    let mut s = crate::config::Settings::open(home, machine);
    s.save(&json!({ "session": id, "sessionBy": "bob" }))?;
    Ok(crate::status::current_session(&s.cfg))
}

/// brain-mode.js bigGraceMs as auto-session.js IDLE_CHECK_MS: two minutes, or less when "Free memory after Bob has
/// been quiet for" is shorter.
pub fn idle_check_ms(cfg: &Value) -> i64 {
    crate::status::keep_ms(cfg).map_or(120_000, |k| (k as i64).min(120_000))
}

/// brain-loading.js armIdleCheck and idleCheck: every two minutes while the desk is quiet, Normal when the graphics
/// card is free and Gaming while something else is using it. Nothing at all while a job runs or with the setting off.
pub fn start_timer(b: &crate::Brain) {
    let me = b.twin();
    let _ = std::thread::Builder::new().name("auto-session".into()).spawn(move || loop {
        let cfg = me.cfg();
        std::thread::sleep(Duration::from_millis(idle_check_ms(&cfg).max(10_000) as u64));
        idle_check(&me);
    });
}

/// One idle check (brain-loading.js idleCheck).
pub fn idle_check(b: &crate::Brain) {
    let cfg = b.cfg();
    if !on(&cfg) {
        return;
    }
    let Some(desk) = b.agent.get() else { return };
    if desk.game_on() || desk.busy() || !desk.quiet_for(idle_check_ms(&cfg) - 1000) {
        return;
    }
    // Lightsmith's own brain idles on the card at about nothing; its Gaming brain lives on the processor. A brain held
    // on the card by this desk when the card reads busy can't be told apart from a game here, so it stays put then.
    let raw = card_busy(read_card(b.outside.as_ref()));
    let mine = raw == Some(true) && desk.link().current().is_some();
    let busy = if mine { None } else { raw };
    let Some(want) = idle_session(&cfg, busy, mine) else { return };
    let Ok(view) = save_pick(&b.home, &b.machine, want) else { return };
    crate::logbook::log(&cfg, "session", &format!("now {want} (Bob's pick, gone quiet)"));
    desk.session_switched();
    desk.broadcast(json!({ "type": "session", "session": view, "by": "idle", "pickedBy": "bob", "line": switch_line(want, "", "idle") }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Option<bool> {
        None
    }

    #[test]
    fn picks_read_like_bobs() {
        let cfg = json!({ "userName": "Sam" });
        let case = PickCase { job_text: "Write the quarterly report".into(), ..Default::default() };
        let p = decide_pick(&cfg, &json!({ "session": "office", "why": "for  the report " }), &case, &none);
        assert_eq!(p.text, "Switching to the Office session for the report.");
        assert_eq!(p.switch_to, Some(("office".into(), "for the report".into())));
        assert_eq!(decide_pick(&cfg, &json!({ "session": "beach" }), &case, &none).text, "Error: pick normal, art, coding, office or gaming.");
        assert_eq!(decide_pick(&cfg, &json!({ "session": "normal" }), &case, &none).text, "You're already in the Normal session. Carry on with the job.");
        // Art only for pictures and sound.
        let p = decide_pick(&cfg, &json!({ "session": "art" }), &case, &none);
        assert!(p.switch_to.is_none() && p.text.starts_with("Stay in the Normal session: Art is only"));
        let pic = PickCase { job_text: "draw me a cat".into(), ..Default::default() };
        assert_eq!(decide_pick(&cfg, &json!({ "session": "art" }), &pic, &none).switch_to, Some(("art".into(), String::new())));
        // Gaming is "light" inside, and the card is read only when leaving it.
        let gaming = json!({ "session": "light" });
        let busy = || Some(true);
        assert!(decide_pick(&gaming, &json!({ "session": "office" }), &case, &busy).text.starts_with("Something (likely the user's game)"));
        assert_eq!(decide_pick(&cfg, &json!({ "session": "gaming" }), &case, &busy).switch_to.unwrap().0, "light");
        let off = json!({ "autoSession": false, "userName": "Sam" });
        assert_eq!(decide_pick(&off, &json!({ "session": "office" }), &case, &none).text, "Error: \"Auto session\" is off, so only Sam changes the session.");
        let again = PickCase { switched_already: true, ..case.clone() };
        assert!(decide_pick(&cfg, &json!({ "session": "office" }), &again, &none).text.starts_with("You've just switched"));
    }

    #[test]
    fn idle_goes_back_to_normal_and_into_gaming_only_for_a_busy_card() {
        let art = json!({ "session": "art" });
        assert_eq!(idle_session(&art, Some(false), false), Some("normal"));
        assert_eq!(idle_session(&art, None, false), Some("normal"));
        assert_eq!(idle_session(&art, None, true), None);
        assert_eq!(idle_session(&art, Some(true), false), Some("light"));
        let gaming = json!({ "session": "light" });
        assert_eq!(idle_session(&gaming, None, false), None);
        assert_eq!(idle_session(&gaming, Some(false), false), Some("normal"));
        assert_eq!(idle_session(&json!({ "session": "light", "gamingLock": true }), Some(false), false), None);
        assert_eq!(idle_session(&json!({ "autoSession": false, "session": "art" }), Some(false), false), None);
        assert_eq!(parse_card("45, 9000\r\n3, 100"), Some((45.0, 9000.0)));
        assert_eq!(card_busy(parse_card("12, 9000")), Some(false));
        assert_eq!(switch_line("normal", "", "idle"), "Back to the Normal session, the lightest one.");
        assert_eq!(switch_line("office", "for the report", "bob"), "Switching to the Office session for the report.");
        assert!(prompt_line(&json!({})).contains("You're in the Normal session now."));
        assert_eq!(prompt_line(&json!({ "autoSession": false })), "");
    }
}
