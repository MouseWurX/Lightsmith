//! The passcode lock (Bob's src/lock.js, lock-settings.js; off unless turned on), on GET/POST /api/lock, POST
//! /api/lock/now, GET /api/lock/state and the lock screen's form (POST /unlock). The passcode never leaves this
//! computer and is never kept: the brain keeps a key that only the passcode opens. Typing it right gives this window
//! a token (the bob_lock cookie) that every call then carries.
use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LockView {
    pub enabled: bool,
    pub passcode_set: bool,
    pub idle_minutes: u64,
    pub encrypt: bool,
    pub min_len: usize,
}

impl LockView {
    pub fn read(v: &Value) -> LockView {
        LockView {
            enabled: v.get("enabled").and_then(|x| x.as_bool()) == Some(true),
            passcode_set: v.get("passcodeSet").and_then(|x| x.as_bool()) == Some(true),
            idle_minutes: v.get("idleMinutes").and_then(|x| x.as_u64()).unwrap_or(0),
            encrypt: v.get("encrypt").and_then(|x| x.as_bool()) == Some(true),
            min_len: v.get("minLength").and_then(|x| x.as_u64()).unwrap_or(4) as usize,
        }
    }

    pub fn summary(&self) -> String {
        if !self.enabled { return if self.passcode_set { "Off. A passcode is saved.".into() } else { "Off.".into() }; }
        let mut s = String::from("On. ");
        s.push_str(&if self.idle_minutes > 0 { format!("Locks after {} minutes of inactivity.", self.idle_minutes) } else { "Asks when Lightsmith starts.".into() });
        if self.encrypt { s.push_str(" Chats and memory are encrypted."); }
        s
    }
}

/// Checks a new passcode before it is sent: long enough, typed the same twice.
pub fn check_new(new: &str, again: &str, min: usize) -> Result<(), String> {
    if new.chars().count() < min { return Err(format!("The passcode needs at least {} characters.", min)); }
    if new.chars().count() > 200 { return Err("That passcode is too long.".into()); }
    if new != again { return Err("The two new passcodes don't match.".into()); }
    Ok(())
}

pub fn new_code_body(new: &str, current: &str) -> Value { json!({ "newPasscode": new, "current": current }) }
pub fn on_body() -> Value { json!({ "enabled": true }) }
/// Turning it off needs the passcode that turned it on.
pub fn off_body(code: &str) -> Value { json!({ "enabled": false, "passcode": code }) }
pub fn idle_body(minutes: u64) -> Value { json!({ "idleMinutes": minutes.min(1440) }) }

/// GET /api/lock/state: whether this window is locked out now.
pub fn locked(v: &Value) -> bool { v.get("locked").and_then(|x| x.as_bool()) == Some(true) }

/// The people the lock screen offers (`<option value="id">Name</option>` in the brain's lock page), owner first.
/// The brain gives this list only in its lock page while locked; read from there until it has a JSON route.
pub fn lock_people(html: &str) -> Vec<(String, String)> {
    let Some(start) = html.find("name=\"who\"") else { return vec![] };
    let end = html[start..].find("</select>").map(|e| start + e).unwrap_or(html.len());
    let mut out = vec![];
    let mut rest = &html[start..end];
    while let Some(i) = rest.find("<option value=\"") {
        rest = &rest[i + 15..];
        let Some(q) = rest.find('"') else { break };
        let id = unescape(&rest[..q]);
        let Some(gt) = rest.find('>') else { break };
        let Some(close) = rest.find("</option>") else { break };
        let name = unescape(&rest[gt + 1..close]);
        out.push((id, if name == "The owner" { "Owner".into() } else { name }));
        rest = &rest[close..];
    }
    out
}

/// The reason the lock page gives for a wrong try (`<p class="bad" role="alert">`).
pub fn lock_error(html: &str) -> Option<String> {
    let i = html.find("role=\"alert\">")? + 13;
    let end = html[i..].find('<')? + i;
    Some(unescape(&html[i..end])).filter(|s| !s.is_empty()).map(|s| s.replace("Bob", "Lightsmith"))
}

fn unescape(s: &str) -> String { s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&") }

/// The lock screen's form, as the brain's own lock page posts it.
pub fn unlock_form(who: &str, code: &str) -> String { format!("who={}&code={}&next=%2F", form_enc(who), form_enc(code)) }

fn form_enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.*".contains(&b) { (b as char).to_string() } else if b == b' ' { "+".into() } else { format!("%{:02X}", b) }).collect()
}

/// Opens the lock: POST /unlock with the passcode. Ok once the brain hands over the lock's cookie (kept for every
/// later call); else the brain's reason. A connect time limit only.
pub fn unlock(base: &str, who: &str, code: &str) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(std::time::Duration::from_secs(5)))
        .http_status_as_error(false).max_redirects(0).build().into();
    let mut r = agent.post(&format!("{}/unlock", base)).header("content-type", "application/x-www-form-urlencoded")
        .send(unlock_form(who, code)).map_err(|_| "The brain is not reachable. Check that it is running.".to_string())?;
    lightsmith_shell::net::keep_lock_cookie(r.headers());
    let status = r.status().as_u16();
    if (300..400).contains(&status) { return Ok(()); }
    let html = r.body_mut().read_to_string().unwrap_or_default();
    Err(lock_error(&html).unwrap_or_else(|| format!("The brain refused the passcode (HTTP {}).", status)))
}

/// The brain's lock page, for the list of people (GET /, answered with the lock page while locked).
pub fn lock_page(base: &str) -> String {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(std::time::Duration::from_secs(5))).http_status_as_error(false).build().into();
    agent.get(&format!("{}/", base)).call().ok().and_then(|mut r| r.body_mut().read_to_string().ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<form method="post" action="/unlock"><h1>Bob is locked</h1>
<label for="w">Who's this?</label><select id="w" name="who"><option value="main">The owner</option><option value="p1">Ana &amp; Co (no passcode)</option><option value="p2">Lee</option></select>
<label for="c">Passcode</label><input id="c" name="code" type="password">
<p class="bad" role="alert">That passcode isn&#39;t right.</p></form>"#;

    #[test]
    fn reads_the_lock_page() {
        assert_eq!(lock_people(PAGE), vec![("main".into(), "Owner".into()), ("p1".into(), "Ana & Co (no passcode)".into()), ("p2".into(), "Lee".into())]);
        assert_eq!(lock_people("<form><input name=\"code\"></form>"), vec![]);
        assert_eq!(lock_error(PAGE).as_deref(), Some("That passcode isn't right."));
        assert_eq!(lock_error("<p>fine</p>"), None);
    }

    #[test]
    fn the_form_and_bodies_match_bobs() {
        assert_eq!(unlock_form("main", "a b&c=1"), "who=main&code=a+b%26c%3D1&next=%2F");
        assert_eq!(off_body("1234"), json!({ "enabled": false, "passcode": "1234" }));
        assert_eq!(idle_body(5000), json!({ "idleMinutes": 1440 }));
        assert_eq!(new_code_body("abcd", ""), json!({ "newPasscode": "abcd", "current": "" }));
        assert!(check_new("abc", "abc", 4).is_err());
        assert!(check_new("abcd", "abce", 4).is_err());
        assert!(check_new("abcd", "abcd", 4).is_ok());
    }

    #[test]
    fn the_summary_says_what_is_on() {
        assert_eq!(LockView::read(&json!({})).summary(), "Off.");
        assert_eq!(LockView::read(&json!({ "passcodeSet": true })).summary(), "Off. A passcode is saved.");
        assert_eq!(LockView::read(&json!({ "enabled": true, "idleMinutes": 15, "encrypt": true })).summary(), "On. Locks after 15 minutes of inactivity. Chats and memory are encrypted.");
        assert!(locked(&json!({ "enabled": true, "locked": true })));
        assert!(!locked(&json!({ "enabled": true, "locked": false })));
    }
}
