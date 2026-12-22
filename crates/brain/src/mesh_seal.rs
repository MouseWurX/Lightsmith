// Sealed SCUT packets between Mesh devices (Bob's scut-seal.js, Brain Engine patch 0006). With SCUT on, every packet
// between two devices sharing a graphics card is signed and scrambled (ChaCha20-Poly1305 in the engine), so nobody
// else on the network can read a lent card's numbers, change them or slip in packets of their own. On by default
// (share.scutSeal) while SCUT is on; a device that seals uses SCUT only with another that does, and the usual link
// otherwise.
//
//   - A link key per pair of devices (32 random bytes), made when they pair (the device that says yes makes it and
//     hands it over with its passcode, over Tailscale). A pair without one agrees it at the first lend, through the
//     same signed-in door.
//   - Each lend has a fresh salt; HMAC-SHA256 of the link key and the salt is that lend's key, and the engines make
//     one per direction and connection from it.
//
// The keys live in bob-net-link-keys.json in the data folder, each value locked by the secret box, readable by this
// account only. Never in config.json, the Settings page, the logs or an answer to another device, except the one
// hand-over above. An address's older key stays under "<address>#<its id>" (two homes on one computer share an
// address), and the oldest go past 64.

use crate::crypto::{hex_decode, hmac_sha256};
use crate::hash;
use crate::js;
use crate::secret_box::{self, LockedBox};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const KEYS_FILE: &str = "bob-net-link-keys.json";
const MAX_KEYS: usize = 64;

fn hex_of(v: &str, len: usize) -> bool {
    v.len() == len && v.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
pub fn is_key(v: &str) -> bool {
    hex_of(v, 64)
}
fn is_salt(v: &str) -> bool {
    hex_of(v, 32)
}
fn is_id(v: &str) -> bool {
    hex_of(v, 16)
}

fn random_hex(n: usize) -> String {
    hash::hex(&crate::vault::random_bytes(n))
}
/// A new link key: 32 random bytes in hex.
pub fn new_link_key() -> String {
    random_hex(32)
}
pub fn new_salt() -> String {
    random_hex(16)
}

/// One lend's key, given to both engines; "" from anything but a real key and salt.
pub fn lend_key(link: &str, salt: &str) -> String {
    if !is_key(link) || !is_salt(salt) {
        return String::new();
    }
    hash::hex(&hmac_sha256(&hex_decode(link), &[b"bob scut seal 1 ", salt.as_bytes()]))
}

/// Whom a key belongs to: the other device's address or name, without the port.
pub fn key_name(address: &str) -> String {
    let a = address.strip_prefix("::ffff:").unwrap_or(address);
    let a = match a.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => h,
        _ => a,
    };
    js::slice(&a.to_lowercase(), 120)
}

/// A link key's public name: the first 8 bytes of its SHA-256. The key itself never travels after pairing.
pub fn key_id(key: &str) -> String {
    if is_key(key) {
        hash::sha256_hex(&hex_decode(key))[..16].to_string()
    } else {
        String::new()
    }
}

/// The link keys of one home.
#[derive(Clone)]
pub struct Keys {
    file: PathBuf,
    lock_on: bool,
    bx: Arc<LockedBox>,
}

impl Keys {
    pub fn new(data_dir: &Path, lock_on: bool, bx: Arc<LockedBox>) -> Self {
        Keys { file: data_dir.join(KEYS_FILE), lock_on, bx }
    }
    pub fn of(b: &crate::Brain) -> Self {
        Keys::new(&b.home.data_dir, crate::mesh::lock_secrets(&b.cfg()), b.locked_box())
    }

    fn read(&self) -> Map<String, Value> {
        let t = std::fs::read(&self.file).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let Ok(raw) = serde_json::from_str::<Value>(&t) else { return Map::new() };
        match secret_box::open_copy(&raw, &self.bx, true) {
            Value::Object(o) => o.into_iter().filter(|(k, v)| !k.is_empty() && v.as_str().is_some_and(is_key)).collect(),
            _ => Map::new(),
        }
    }

    fn write(&self, all: Map<String, Value>) -> bool {
        let ok = secret_box::write_all_locked(&self.file, self.lock_on, &self.bx, &Value::Object(all)).is_ok();
        #[cfg(unix)]
        if ok {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o600));
        }
        ok
    }

    /// The key kept for this address, or "".
    pub fn link_key(&self, address: &str) -> String {
        self.read().get(&key_name(address)).and_then(Value::as_str).unwrap_or("").to_string()
    }

    /// Keeps a key for this address; false when it isn't a key or couldn't be saved.
    pub fn save(&self, address: &str, key: &str) -> bool {
        let name = key_name(address);
        if name.is_empty() || !is_key(key) {
            return false;
        }
        crate::saving::one_writer(&self.file, || {
            let mut all = self.read();
            if let Some(was) = all.shift_remove(&name).and_then(|v| v.as_str().map(str::to_string)).filter(|w| w != key) {
                all.insert(format!("{name}#{}", key_id(&was)), json!(was));
            }
            all.insert(name.clone(), json!(key));
            let extra = all.len().saturating_sub(MAX_KEYS);
            self.write(all.into_iter().skip(extra).collect())
        })
    }

    pub fn forget(&self, address: &str) -> bool {
        crate::saving::one_writer(&self.file, || {
            let mut all = self.read();
            all.shift_remove(&key_name(address)).is_some() && self.write(all)
        })
    }

    /// The key with this id, whichever address it is kept under; "" when none is.
    pub fn by_id(&self, id: &str) -> String {
        if !is_id(id) {
            return String::new();
        }
        self.read().values().filter_map(Value::as_str).find(|k| key_id(k) == id).unwrap_or("").to_string()
    }

    /// What a borrowing device sends with "lend me your card": that it seals, and which key it holds, or needs one.
    pub fn ask(&self, address: &str) -> Value {
        let k = self.link_key(address);
        if k.is_empty() {
            json!({ "want": true, "newKey": true })
        } else {
            json!({ "want": true, "kid": key_id(&k) })
        }
    }

    /// The lending side of one lend. `ask`: `clean_ask` of the request; `asker`: the asking device's address.
    pub fn lender(&self, on: bool, ask: Option<&Value>, asker: &str, salt: &str, log: &dyn Fn(&str)) -> LenderSeal {
        if !on {
            return LenderSeal::default();
        }
        let kid = ask.and_then(|a| a["kid"].as_str()).unwrap_or("");
        let mut link = self.by_id(kid);
        let mut handed = false;
        // A key this device doesn't know is replaced at once: the ask came through the signed-in door, so handing one
        // over is as safe as at pairing.
        let rekey = !kid.is_empty() && link.is_empty();
        if rekey || ask.is_some_and(|a| a["newKey"] == true) {
            link = new_link_key();
            handed = self.save(asker, &link);
            if !handed {
                link.clear();
            }
        }
        if link.is_empty() {
            log(&format!("lent graphics card: {}, so the usual link is used", if ask.is_some() { "no SCUT key could be agreed with the other device" } else { "the other device doesn't seal SCUT packets" }));
            // A key nobody else has: the engines can't agree on SCUT and stay on the usual link.
            return LenderSeal { key: Some(new_link_key()), reply: ask.map(|_| json!({ "unknownKey": true })), sealed: false };
        }
        if rekey {
            log(&format!("lent graphics card: new SCUT key agreed with {}", key_name(asker)));
        }
        let mut reply = json!({ "salt": salt });
        if handed {
            reply["linkKey"] = json!(link);
        }
        LenderSeal { key: Some(lend_key(&link, salt)), reply: Some(reply), sealed: true }
    }

    /// The borrowing side, from the lender's reply: the key for the engine to use with that card, or "off" for no SCUT
    /// with it.
    pub fn borrower(&self, address: &str, reply: Option<&Value>, asked: Option<&Value>) -> String {
        let off = "off".to_string();
        let Some(reply) = reply.filter(|r| r.is_object()) else { return off };
        if asked.is_some_and(|a| a["newKey"] == true || a["kid"].is_string()) {
            if let Some(k) = reply["linkKey"].as_str() {
                self.save(address, k);
            }
        }
        if reply["unknownKey"] == true {
            self.forget(address);
            return off;
        }
        let k = lend_key(&self.link_key(address), reply["salt"].as_str().unwrap_or(""));
        if k.is_empty() {
            off
        } else {
            k
        }
    }
}

/// One lend, on the lending side.
#[derive(Default, PartialEq, Clone)]
pub struct LenderSeal {
    /// GGML_RPC_SCUT_KEY for the card server; None with sealing off.
    pub key: Option<String>,
    /// `seal` in the answer to the asking device.
    pub reply: Option<Value>,
    pub sealed: bool,
}

/// Keeps a link key for `address`; what pairing calls with the key it made or was handed.
pub fn save_link_key(b: &crate::Brain, address: &str, key: &str) -> bool {
    Keys::of(b).save(address, key)
}

/// The asking device's `seal`, holding only what this side understands; None when it doesn't seal.
pub fn clean_ask(s: Option<&Value>) -> Option<Value> {
    let s = s.filter(|s| s["want"] == true)?;
    if s["newKey"] == true {
        return Some(json!({ "want": true, "newKey": true }));
    }
    Some(json!({ "want": true, "kid": s["kid"].as_str().filter(|k| is_id(k)).unwrap_or("") }))
}

/// GGML_RPC_SCUT_KEYS for llama-server: "host:port=key,..." for each lent card.
pub fn keys_env(keys: &[(String, String)]) -> String {
    keys.iter().map(|(at, k)| format!("{at}={k}")).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A home's keys, locked by a made-up box.
    fn keys(tag: &str) -> Keys {
        let d = std::env::temp_dir().join(format!("ls-mesh-seal-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Keys::new(&d, true, Arc::new(LockedBox::with_key([7; 32], "test")))
    }
    const L: &str = "100.101.1.2:7777";
    const B: &str = "100.102.0.7";
    const SALT: &str = "00112233445566778899aabbccddeeff";
    fn quiet(_: &str) {}

    #[test]
    fn keys_and_salts() {
        let (k, s) = (new_link_key(), new_salt());
        assert!(is_key(&k) && is_salt(&s) && new_link_key() != k);
        assert!(is_key(&lend_key(&k, &s)) && lend_key(&k, &new_salt()) != lend_key(&k, &s));
        assert_eq!((lend_key("nope", &s), lend_key(&k, "x")), (String::new(), String::new()));
        assert_eq!(key_name("::ffff:100.101.1.2"), "100.101.1.2");
        assert_eq!(key_name("Go.Tail.ts.net:7777"), "go.tail.ts.net");
    }

    #[test]
    fn a_lend_key_is_the_one_bob_makes() {
        // scut-seal.js lendKey('ab' x 32, SALT) and keyId, from Node 22.
        assert_eq!(lend_key(&"ab".repeat(32), SALT), "05baa7465b336b146c2d3f9022fe6258466ed6439c09603f3f828174dc2d8000");
        assert_eq!(key_id(&"ab".repeat(32)), "9a2db2e23f1504cd");
    }

    #[test]
    fn a_key_is_kept_locked_and_found_again() {
        let ks = keys("kept");
        let k = new_link_key();
        assert!(ks.link_key(B).is_empty() && ks.save(&format!("{B}:7777"), &k));
        assert_eq!((ks.link_key(B), ks.by_id(&key_id(&k))), (k.clone(), k.clone()));
        assert!(!std::fs::read_to_string(&ks.file).unwrap().contains(&k), "locked in the file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&ks.file).unwrap().permissions().mode() & 0o077, 0);
        }
        assert!(!ks.save("100.101.1.3", "not a key") && ks.by_id("../x").is_empty());
        // A second home on the same address: the first key stays findable by its id.
        let k2 = new_link_key();
        assert!(ks.save(B, &k2));
        assert_eq!((ks.link_key(B), ks.by_id(&key_id(&k))), (k2, k));
        assert!(ks.forget(B) && ks.link_key(B).is_empty() && !ks.forget(B));
        std::fs::write(&ks.file, r#"{"100.1.1.1":"short","100.1.1.2":5}"#).unwrap();
        assert!(ks.link_key("100.1.1.1").is_empty() && ks.link_key("100.1.1.2").is_empty());
        // A box that doesn't open keeps nothing rather than write a key in plain words.
        let shut = Keys { bx: Arc::new(LockedBox::closed("file", true)), ..ks };
        assert!(!shut.save(B, &new_link_key()));
    }

    #[test]
    fn the_oldest_keys_go_past_64() {
        let ks = keys("many");
        for i in 0..66 {
            assert!(ks.save(&format!("100.100.0.{i}"), &new_link_key()));
        }
        assert!(ks.link_key("100.100.0.1").is_empty() && !ks.link_key("100.100.0.2").is_empty());
    }

    #[test]
    fn both_devices_agree_one_key_for_a_lend() {
        let (len, bor) = (keys("lender"), keys("borrower"));
        let ask = bor.ask(L);
        assert_eq!(ask, json!({ "want": true, "newKey": true }));
        let side = len.lender(true, clean_ask(Some(&ask)).as_ref(), B, SALT, &quiet);
        let r = side.reply.clone().unwrap();
        assert!(side.sealed && len.link_key(B) == r["linkKey"]);
        assert_eq!(Some(bor.borrower(L, Some(&r), Some(&ask))), side.key);
        // Next time the key is named by its id only, whichever address was asked, and never travels again.
        let ask = bor.ask(L);
        assert_eq!(ask["kid"], key_id(&len.link_key(B)));
        let side = len.lender(true, clean_ask(Some(&ask)).as_ref(), "172.16.9.18", &new_salt(), &quiet);
        assert!(side.sealed && side.reply.as_ref().unwrap().get("linkKey").is_none());
        assert_eq!(Some(bor.borrower(L, side.reply.as_ref(), Some(&ask))), side.key);
        // A lender that lost it agrees a new one at once.
        let lost = keys("lost");
        let side = lost.lender(true, clean_ask(Some(&ask)).as_ref(), B, SALT, &quiet);
        assert!(side.sealed);
        assert_eq!(Some(bor.borrower(L, side.reply.as_ref(), Some(&ask))), side.key);
    }

    #[test]
    fn without_an_agreed_key_there_is_no_scut() {
        let bor = keys("off");
        bor.save(L, &new_link_key());
        let ask = bor.ask(L);
        let shut = Keys { bx: Arc::new(LockedBox::closed("file", true)), ..keys("shut") };
        let side = shut.lender(true, clean_ask(Some(&ask)).as_ref(), B, SALT, &quiet);
        assert!(!side.sealed && side.key.as_deref().is_some_and(is_key));
        assert_eq!(side.reply, Some(json!({ "unknownKey": true })));
        assert_eq!(bor.borrower(L, side.reply.as_ref(), Some(&ask)), "off");
        assert_eq!(bor.ask(L)["newKey"], true, "a new one next time");
        // A device that doesn't seal, and sealing off here.
        let ks = keys("plain");
        let side = ks.lender(true, None, B, SALT, &quiet);
        assert!(!side.sealed && side.reply.is_none() && side.key.is_some());
        assert!(ks.lender(false, Some(&ask), B, SALT, &quiet) == LenderSeal::default());
        assert_eq!(bor.borrower(L, None, Some(&ask)), "off");
    }

    #[test]
    fn only_what_is_understood_is_kept_from_the_ask() {
        assert_eq!(clean_ask(Some(&json!({ "want": true, "kid": "x", "linkKey": "a" }))), Some(json!({ "want": true, "kid": "" })));
        assert_eq!((clean_ask(Some(&json!({ "want": "yes" }))), clean_ask(None)), (None, None));
        assert_eq!(keys_env(&[("100.101.1.2:50052".into(), "k1".into()), ("172.16.9.5:50052".into(), "off".into())]), "100.101.1.2:50052=k1,172.16.9.5:50052=off");
    }
}
