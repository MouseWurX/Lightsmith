//! HTTP to the brain for the settings page. Like bob-talk's client (a time limit on connecting only, never on the
//! whole request), plus the two things settings need: the HTTP status (428 asks for a privacy card) and the
//! `x-bob-privacy-ok` header that confirms one.
use serde_json::Value;
use lightsmith_shell::net::{keep_lock_cookie, signed};
use std::time::Duration;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(5))).http_status_as_error(false).build().into()
}

pub const UNREACHABLE: &str = "The brain is not reachable. Check that it is running.";

/// GET or POST `path` on `base`; returns the HTTP status and the JSON answer (null when the body is not JSON).
pub fn call(base: &str, method: &str, path: &str, body: Option<&Value>, privacy_ok: &str) -> Result<(u16, Value), String> {
    let url = format!("{}{}", base, path);
    let res = if method == "GET" {
        signed(agent().get(&url)).call()
    } else {
        let mut r = signed(agent().post(&url).header("x-bob", "1"));
        if !privacy_ok.is_empty() { r = r.header("x-bob-privacy-ok", privacy_ok); }
        r.send_json(body.cloned().unwrap_or(Value::Object(Default::default())))
    };
    let mut r = res.map_err(|_| UNREACHABLE.to_string())?;
    keep_lock_cookie(r.headers());
    let status = r.status().as_u16();
    Ok((status, r.body_mut().read_json::<Value>().unwrap_or(Value::Null)))
}

/// The error a 200 answer can still carry (Bob answers some refusals with `ok: false` and a reason, or `...Why`).
pub fn refusal(status: u16, v: &Value) -> Option<String> {
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    if !(200..300).contains(&status) { return Some(text("error").or_else(|| text("why")).unwrap_or_else(|| format!("The brain refused the change (HTTP {}).", status))); }
    if v.get("ok") == Some(&Value::Bool(false)) { return Some(text("error").or_else(|| text("why")).unwrap_or_else(|| "The brain refused the change.".into())); }
    v.as_object()?.iter().find(|(k, x)| (k.ends_with("Why") || k.ends_with("Error")) && x.as_str().is_some_and(|s| !s.is_empty())).map(|(_, x)| x.as_str().unwrap_or("").to_string())
}
