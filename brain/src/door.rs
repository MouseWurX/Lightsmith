// Who is calling (server.js's door, before any route): this computer (isLocal), a phone or another of your Bobs
// through the open door (isRemote), or nobody Bob answers (403 bad host). bob-core asks here for every request a Rust
// route would answer and fills Call.local, Call.remote and Call.peer from it, so a route sees what Node's sees.
//
// isLocal: a Host of this computer's own address (127.0.0.1, localhost, [::1] with Bob's port) from a loopback socket.
// isRemote: not local, the door open (on, a passcode of 6 or more), a Host the door serves (remote.hosts, or this
// computer's own Tailscale addresses and, with Home network access on, its home addresses, all with Bob's port), and a
// socket address from loopback, Tailscale, or this home network while Home network access is on. A remote call is
// signed in when it carries the door's cookie (bob_auth, sha256 of "bob:<passcode>:<agentDir>").

use crate::bob_net_talk::from_allowed;
use crate::js::{self, get};
use crate::lenders::{door_open, net_cfg, passcode_of};
use crate::Brain;
use serde_json::Value;

/// What the door made of one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Seen {
    pub local: bool,
    pub remote: bool,
    /// A remote call carrying the door's cookie (Node's hasCookie).
    pub signed_in: bool,
}

fn plain(a: &str) -> &str {
    a.strip_prefix("::ffff:").unwrap_or(a)
}

fn loopback(peer: &str) -> bool {
    matches!(peer, "127.0.0.1" | "::1" | "::ffff:127.0.0.1")
}

/// server.js authToken: what the door's cookie holds.
pub fn auth_token(cfg: &Value) -> String {
    let pass = passcode_of(crate::js::at(cfg, &["remote", "passcode"]));
    crate::hash::sha256_hex(format!("bob:{pass}:{}", js::string_or_empty(get(cfg, "agentDir"))).as_bytes())
}

/// server.js hasCookie: the bob_auth cookie equals the door's token (compared in constant time).
pub fn has_cookie(cfg: &Value, cookie_header: &str) -> bool {
    let Some(c) = cookie_header.split(';').map(|x| x.trim_start()).find(|x| x.starts_with("bob_auth=")) else { return false };
    let v = &c.as_bytes()[9..];
    let t = auth_token(cfg);
    let t = t.as_bytes();
    v.len() == t.len() && v.iter().zip(t).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// server.js ownTsHosts: this computer's Tailscale addresses, and its home addresses while Home network access is on,
/// with Bob's port.
fn own_hosts(b: &Brain, cfg: &Value) -> Vec<String> {
    let port = js::string(get(cfg, "port"));
    let mut ips = crate::net_here::tailscale_ips(&b.machine);
    if crate::pairing::remote_home(cfg) {
        ips.extend(crate::pairing::door_ips_now(b).into_iter().map(|m| m.address));
    }
    ips.into_iter().map(|ip| format!("{ip}:{port}")).collect()
}

/// The door's verdict for a request with this Host header, socket address and Cookie header.
pub fn see(b: &Brain, host: &str, peer: &str, cookie: &str) -> Seen {
    let cfg = net_cfg(b);
    let host = host.to_lowercase();
    let port = js::string(get(&cfg, "port"));
    let local_host = [format!("127.0.0.1:{port}"), format!("localhost:{port}"), format!("[::1]:{port}")].contains(&host);
    let local = local_host && loopback(peer);
    if local {
        return Seen { local, remote: false, signed_in: false };
    }
    if !door_open(&cfg) {
        return Seen::default();
    }
    let listed = js::concat_list(crate::js::at(&cfg, &["remote", "hosts"])).iter().any(|h| js::string(Some(h)).to_lowercase() == host);
    let remote = (listed || own_hosts(b, &cfg).contains(&host)) && from_allowed(b, &cfg, plain(peer));
    Seen { local: false, remote, signed_in: remote && has_cookie(&cfg, cookie) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_cookie_is_the_doors_token() {
        let cfg = json!({ "remote": { "passcode": "made-up-pass" }, "agentDir": "home-a" });
        let t = auth_token(&cfg);
        assert_eq!(t, crate::hash::sha256_hex(b"bob:made-up-pass:home-a"));
        assert!(has_cookie(&cfg, &format!("x=1; bob_auth={t}")));
        assert!(!has_cookie(&cfg, &format!("bob_auth={}x", t)));
        assert!(!has_cookie(&cfg, "bob_auth=abc"));
        assert!(!has_cookie(&cfg, ""));
    }
}
