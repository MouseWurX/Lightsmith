// What Maestro (Wan2GP) has, while it is switched on (maestro.enabled) and running on this computer (maestro.js
// maestroModels and readModels). Maestro is opt-in: Bob paints and films himself by default. Asked over plain HTTP,
// on this computer only, with a connect timeout and a five-second wait for each read (Node allows five seconds in all).

use crate::js::{get, truthy};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::time::Duration;

/// maestro.js maestroUrl: Maestro must be on this computer; anything else is never asked.
fn maestro_addr(cfg: &Value) -> Option<String> {
    let u = crate::js::at(cfg, &["maestro", "url"]).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("http://127.0.0.1:42003");
    let rest = u.strip_prefix("http://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let (name, port) = match host.rsplit_once(':') {
        Some((n, p)) => (n, p.parse::<u16>().ok()?),
        None => (host, 80),
    };
    matches!(name, "127.0.0.1" | "localhost").then(|| format!("127.0.0.1:{port}"))
}

/// GET /api/v1/models, as JSON, or None when Maestro doesn't answer well.
fn ask(addr: &str) -> Option<Value> {
    let a: std::net::SocketAddr = addr.parse().ok()?;
    let mut s = std::net::TcpStream::connect_timeout(&a, Duration::from_secs(5)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(format!("GET /api/v1/models HTTP/1.1\r\nHost: {addr}\r\ncontent-type: application/json\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status: u16 = head.split_whitespace().nth(1)?.parse().ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { unchunk(body) } else { body.to_string() };
    serde_json::from_str(&body).ok()
}

fn unchunk(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((n, rest)) = s.split_once("\r\n") {
        let n = usize::from_str_radix(n.trim(), 16).unwrap_or(0);
        if n == 0 || rest.len() < n {
            break;
        }
        out.push_str(&rest[..n]);
        s = rest[n..].trim_start_matches("\r\n");
    }
    out
}

/// maestro.js readModels: whatever shape the list has, as [{ modelType, label, kind, downloaded }].
pub fn read_models(raw: &Value) -> Vec<Value> {
    let image = regex::Regex::new(r"(?i)^(flux|flux2|qwen|z_image|hidream|krea2)").unwrap();
    let skip = regex::Regex::new(r"(?i)^(tts|qwen3_tts|ace_step|kugelaudio|minimax_music|mmaudio)").unwrap();
    let mut out: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let s = |o: &Value, k: &str| get(o, k).filter(|v| truthy(Some(v))).map(|v| crate::js::string(Some(v)));
    let mut add = |o: &Value, family: Option<&str>| {
        let id = if let Some(x) = o.as_str() { Some(x.to_string()) } else { s(o, "model_type").or_else(|| s(o, "id")).or_else(|| s(o, "model")).or_else(|| s(o, "name")) };
        let Some(id) = id.filter(|i| !i.is_empty() && !seen.contains(i)) else { return };
        let fam = if o.is_object() { s(o, "family").or_else(|| s(o, "base")).or_else(|| s(o, "architecture")) } else { None }.or_else(|| family.map(str::to_string)).unwrap_or_else(|| id.clone());
        if skip.is_match(&id) || skip.is_match(&fam) {
            return;
        }
        seen.push(id.clone());
        let name = if o.is_object() { s(o, "display_name").or_else(|| s(o, "label")).or_else(|| s(o, "title")).or_else(|| s(o, "name")).unwrap_or_else(|| id.clone()) } else { id.clone() };
        if o.is_object() && truthy(get(o, "generates_audio")) && !truthy(get(o, "is_t2v")) && !truthy(get(o, "is_i2v")) {
            return;
        }
        let dl = if o.is_object() {
            ["is_downloaded", "downloaded", "installed", "available"].iter().find_map(|k| get(o, k).filter(|v| !v.is_null()).cloned()).or_else(|| {
                get(o, "status").filter(|v| truthy(Some(v))).map(|st| json!(regex::Regex::new(r"(?i)ready|downloaded|installed").unwrap().is_match(&crate::js::string(Some(st)))))
            })
        } else {
            None
        };
        let flag = o.is_object() && (truthy(get(o, "image_outputs")) || truthy(get(o, "image_mode")) || regex::Regex::new(r"(?i)image").unwrap().is_match(&s(o, "output_type").or_else(|| s(o, "type")).unwrap_or_default()));
        let kind = if flag || image.is_match(&fam) || image.is_match(&id) { "images" } else { "video" };
        out.push(json!({ "modelType": id, "label": name, "kind": kind, "downloaded": dl.map(|d| json!(truthy(Some(&d)))).unwrap_or(Value::Null) }));
    };
    fn walk(v: &Value, family: Option<&str>, depth: u32, add: &mut dyn FnMut(&Value, Option<&str>)) {
        if depth > 4 || v.is_null() {
            return;
        }
        match v {
            Value::Array(a) => {
                for x in a {
                    let named = x.is_string() || ["model_type", "id", "model"].iter().any(|k| truthy(get(x, k)));
                    if named {
                        add(x, family);
                    } else {
                        walk(x, family, depth + 1, add);
                    }
                }
            }
            Value::Object(o) => {
                if truthy(o.get("model_type")) {
                    return add(v, family);
                }
                for (k, x) in o {
                    let fam = if ["models", "families", "data", "items"].contains(&k.as_str()) { family } else { family.or(Some(k.as_str())) };
                    walk(x, fam, depth + 1, add);
                }
            }
            _ => {}
        }
    }
    walk(raw, None, 0, &mut add);
    out
}

/// maestro.js maestroModels while Maestro is switched on; [] when it is off or doesn't answer.
pub fn models(cfg: &Value) -> Vec<Value> {
    if !truthy(crate::js::at(cfg, &["maestro", "enabled"])) {
        return Vec::new();
    }
    maestro_addr(cfg).and_then(|a| ask(&a)).map(|raw| read_models(&raw)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_any_shape_and_stays_on_this_computer() {
        let raw = json!({ "families": { "wan": [{ "model_type": "t2v_14B", "display_name": "Wan 14B", "is_downloaded": false }], "flux": ["flux_dev"] }, "tts": [{ "id": "tts_x" }] });
        assert_eq!(read_models(&raw), vec![
            json!({ "modelType": "t2v_14B", "label": "Wan 14B", "kind": "video", "downloaded": false }),
            json!({ "modelType": "flux_dev", "label": "flux_dev", "kind": "images", "downloaded": null }),
        ]);
        assert_eq!(maestro_addr(&json!({})), Some("127.0.0.1:42003".into()));
        assert_eq!(maestro_addr(&json!({ "maestro": { "url": "http://192.168.1.9:42003" } })), None);
        assert!(models(&json!({ "maestro": { "enabled": false } })).is_empty());
    }
}
