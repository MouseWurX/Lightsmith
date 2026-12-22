// The passcode lock's cookie, shared by every client in this program. The brain on this computer gives one (bob_lock) to
// whoever types the right passcode (POST /unlock) or turns the lock on, and asks for it on every call after that. It is
// kept in memory only, one per brain address, and is never sent anywhere but to that address on this computer.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use ureq::http::{HeaderValue, Uri};

#[derive(Default)]
struct Held {
    token: String,
    /// The brain said it is locked, and no passcode has opened it since.
    locked: bool,
}

fn held() -> &'static Mutex<HashMap<String, Held>> {
    static H: OnceLock<Mutex<HashMap<String, Held>>> = OnceLock::new();
    H.get_or_init(Default::default)
}

/// "127.0.0.1:7777" for an address on this computer, None for any other.
fn here(uri: &Uri) -> Option<String> {
    let host = uri.host()?;
    matches!(host, "127.0.0.1" | "localhost" | "[::1]").then(|| format!("{host}:{}", uri.port_u16().unwrap_or(80)))
}

/// The bob_lock value in a Set-Cookie header, when it has one.
fn token_of(set_cookie: &str) -> Option<&str> {
    set_cookie.split(';').next()?.trim().strip_prefix("bob_lock=").filter(|t| !t.is_empty())
}

/// The client every call to the brain uses: a time limit on connecting only, never on the whole request, an error
/// status given back as an answer, and the lock's cookie.
pub fn agent(connect: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(connect)
        .http_status_as_error(false)
        .middleware(|mut req: ureq::http::Request<ureq::SendBody>, next: ureq::middleware::MiddlewareNext| {
            let at = here(req.uri());
            // These answer behind the lock too, so their answers say nothing about it.
            let (path, told) = (req.uri().path(), ["/api/lock/state", "/api/status", "/api/core/health"]);
            let tells = !told.contains(&path) && !path.starts_with("/unlock");
            let sent = at.as_ref().and_then(|a| held().lock().unwrap().get(a).map(|h| h.token.clone())).unwrap_or_default();
            if let Ok(v) = HeaderValue::from_str(&format!("bob_lock={sent}")) {
                if !sent.is_empty() { req.headers_mut().insert("cookie", v); }
            }
            let res = next.handle(req)?;
            if let Some(at) = at {
                let fresh = res.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).find_map(token_of);
                let mut all = held().lock().unwrap();
                if let Some(t) = fresh {
                    all.insert(at, Held { token: t.to_string(), locked: false });
                } else if res.headers().contains_key("x-lightsmith-locked") {
                    let h = all.entry(at).or_default();
                    // An answer to a call sent before the passcode went in says nothing about now.
                    if h.token == sent { h.locked = true; }
                } else if tells && res.status().is_success() {
                    // The lock was switched off somewhere else.
                    if let Some(h) = all.get_mut(&at) { h.locked = false; }
                }
            }
            Ok(res)
        })
        .build()
        .into()
}

/// Whether the brain at `base` ("http://127.0.0.1:7777") is behind its passcode lock for this program.
pub fn locked(base: &str) -> bool {
    base.parse::<Uri>().ok().and_then(|u| here(&u)).is_some_and(|a| held().lock().unwrap().get(&a).is_some_and(|h| h.locked))
}

/// Someone who can sign in at the lock: the owner first, then everyone on the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub passcode: bool,
}

/// Where a forgotten passcode is reset, for the windows that can't do it themselves.
pub const FORGOT: &str = "Forgot it? Reset it on the lock screen of the Lightsmith window.";

/// Who can sign in. The list is there while the lock is closed; the owner always is.
pub fn people(bob: &crate::net::Bob) -> Vec<Person> {
    let v = bob.get("/api/lock/state").unwrap_or_default();
    let text = |p: &serde_json::Value, k: &str| p[k].as_str().unwrap_or("").to_string();
    let mut out = vec![Person { id: "main".into(), name: "Owner".into(), passcode: true }];
    out.extend(v["people"].as_array().into_iter().flatten().map(|p| Person { id: text(p, "id"), name: text(p, "name"), passcode: p["passcode"] == true }));
    out
}

/// The passcode, typed here. The cookie that comes back is kept for every call after it.
pub fn unlock(bob: &crate::net::Bob, who: &str, code: &str) -> Result<(), String> { bob.post("/unlock", &serde_json::json!({ "who": who, "code": code })).map(|_| ()) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// Answers one request per canned answer, and gives back what each request said.
    fn brain(answers: Vec<&'static str>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            answers.into_iter().map(|a| {
                let (mut s, _) = l.accept().unwrap();
                let mut got = Vec::new();
                let mut buf = [0u8; 1024];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") { let n = s.read(&mut buf).unwrap(); got.extend_from_slice(&buf[..n]); }
                // Read the body too: on Windows, closing a socket with unread bytes resets it before the answer arrives.
                let head = String::from_utf8_lossy(&got).to_lowercase();
                let end = head.find("\r\n\r\n").unwrap() + 4;
                let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                while got.len() < end + len { let n = s.read(&mut buf).unwrap(); if n == 0 { break; } got.extend_from_slice(&buf[..n]); }
                write!(s, "HTTP/1.1 {a}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
                String::from_utf8_lossy(&got).to_lowercase()
            }).collect()
        });
        (base, t)
    }

    #[test]
    fn the_passcodes_cookie_is_kept_for_every_client_after_it() {
        let (base, t) = brain(vec!["401 No\r\nx-lightsmith-locked: 1", "200 OK\r\nset-cookie: bob_lock=abc; HttpOnly; Path=/", "200 OK", "401 No\r\nx-lightsmith-locked: 1"]);
        let get = || agent(None).get(&format!("{base}/x")).call().unwrap();
        assert!(!locked(&base));
        get();
        assert!(locked(&base));
        get();
        assert!(!locked(&base), "the passcode opened it");
        get();
        get();
        assert!(locked(&base), "locked again by the brain");
        let got = t.join().unwrap();
        assert!(!got[1].contains("cookie:") && got[2].contains("cookie: bob_lock=abc"), "{got:?}");
    }

    #[test]
    fn a_window_of_its_own_signs_in_with_the_passcode() {
        let (base, t) = brain(vec!["401 No\r\nx-lightsmith-locked: 1", "200 OK", "200 OK\r\nset-cookie: bob_lock=abc; HttpOnly; Path=/"]);
        let bob = crate::net::Bob { base: base.clone() };
        let _ = bob.get("/api/history");
        assert!(locked(&base));
        assert_eq!(people(&bob).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["main"]);
        unlock(&bob, "main", "code").unwrap();
        assert!(!locked(&base));
        assert!(t.join().unwrap()[2].starts_with("post /unlock"));
    }

    #[test]
    fn a_lock_switched_off_elsewhere_is_noticed() {
        let (base, t) = brain(vec!["401 No\r\nx-lightsmith-locked: 1", "200 OK", "200 OK"]);
        let get = |p: &str| agent(None).get(&format!("{base}{p}")).call().unwrap();
        get("/api/events");
        get("/api/lock/state");
        assert!(locked(&base), "that one answers behind the lock too");
        get("/api/events");
        assert!(!locked(&base));
        t.join().unwrap();
    }

    #[test]
    fn no_other_computer_gets_it() {
        let h = |u: &str| here(&u.parse().unwrap());
        assert_eq!(h("http://127.0.0.1:7777/x").as_deref(), Some("127.0.0.1:7777"));
        assert_eq!(h("https://example.com/x"), None);
        assert_eq!(h("http://127.0.0.1.example.com/x"), None);
    }
}
