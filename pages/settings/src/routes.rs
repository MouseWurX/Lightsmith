//! Where each setting lives in the brain's API (`routes.json`, described in ROUTES.md). Pure functions: the page and
//! the tests share them, and `tools/roundtrip.py` applies the same rules against a running Node brain.
use serde_json::{Map, Value};

/// The route map shipped with Lightsmith.
pub fn shipped() -> Value { serde_json::from_str(include_str!("../routes.json")).expect("routes.json is valid") }

/// One setting's place in the API, with the defaults filled in.
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub key: String,
    /// The key after a matching prefix (the whole key otherwise).
    pub rest: String,
    pub get: String,
    pub read: String,
    pub post: String,
    pub method: String,
    pub write: Option<Value>,
    pub map: Vec<(Value, Value)>,
    pub options: Option<Value>,
    pub write_only: Option<Value>,
    pub local: bool,
    pub action: Option<Value>,
    /// The value when the answer leaves the key out.
    pub absent: Option<Value>,
    /// `(from, at)`: the route rebuilds the whole object, so the change is merged onto the current one first.
    pub whole: Option<(String, String)>,
    pub skip: Option<String>,
    /// The brain applies it at its next start.
    pub restart: bool,
}

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(str::to_string) }

pub fn resolve(routes: &Value, key: &str) -> Route {
    let mut rest = key.to_string();
    let mut prefixed = false;
    let entry = match routes.get("keys").and_then(|k| k.get(key)) {
        Some(e) => e.clone(),
        None => routes.get("prefixes").and_then(|p| p.as_array()).into_iter().flatten()
            .find(|p| p.get("prefix").and_then(|x| x.as_str()).is_some_and(|px| key.starts_with(px)))
            .map(|p| { let px = p["prefix"].as_str().unwrap_or(""); rest = key[px.len()..].to_string(); prefixed = true; p.clone() })
            .unwrap_or(Value::Null),
    };
    let d = routes.get("default").cloned().unwrap_or(Value::Null);
    let read = s(&entry, "read").unwrap_or_else(|| if prefixed { "{rest}".into() } else { key.to_string() });
    Route {
        key: key.into(),
        get: s(&entry, "get").or_else(|| s(&d, "get")).unwrap_or_else(|| "/api/settings".into()),
        post: s(&entry, "post").or_else(|| s(&d, "post")).unwrap_or_else(|| "/api/settings".into()),
        method: s(&entry, "method").unwrap_or_else(|| "POST".into()),
        read: read.replace("{rest}", &rest).replace("{key}", key),
        write: entry.get("write").cloned(),
        map: entry.get("map").and_then(|m| m.as_array()).into_iter().flatten()
            .filter_map(|p| Some((p.get(0)?.clone(), p.get(1)?.clone()))).collect(),
        options: entry.get("options").cloned(),
        write_only: entry.get("writeOnly").cloned(),
        local: entry.get("local").and_then(|l| l.as_bool()).unwrap_or(false),
        action: entry.get("action").cloned(),
        absent: entry.get("absent").cloned(),
        whole: entry.get("whole").and_then(|w| Some((s(w, "from")?, s(w, "at")?))),
        skip: s(&entry, "skip"),
        restart: entry.get("restart").and_then(|r| r.as_bool()).unwrap_or(false),
        rest,
    }
}

/// The value at a dotted path ("a.b.0.c"); digits index arrays. An empty path is the whole value.
pub fn dig<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() { return Some(v); }
    // A flat key that itself has dots in it ("llamacpp.port") is matched whole first.
    if let Some(x) = v.as_object().and_then(|m| m.get(path)) { return Some(x); }
    let (head, rest) = path.split_once('.').unwrap_or((path, ""));
    let next = match v {
        Value::Object(m) => m.get(head),
        Value::Array(a) => head.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    }?;
    dig(next, rest)
}

fn dig_mut<'a>(v: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(v, |cur, p| match cur { Value::Object(m) => m.get_mut(p), _ => None })
}

/// Deep merge: objects key by key, anything else replaced.
pub fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => for (k, v) in o { merge(b.entry(k).or_insert(Value::Null), v); },
        (b, o) => *b = o,
    }
}

/// `a.b` and a value -> `{"a": {"b": value}}`.
pub fn nested(path: &str, v: Value) -> Value {
    path.split('.').rev().fold(v, |acc, p| { let mut m = Map::new(); m.insert(p.to_string(), acc); Value::Object(m) })
}

fn subst(t: &Value, key: &str, rest: &str, v: &Value) -> Value {
    let text = |x: &str| x.replace("{rest}", rest).replace("{key}", key);
    match t {
        Value::String(x) if x == "$v" => v.clone(),
        Value::String(x) => Value::String(text(x)),
        Value::Array(a) => Value::Array(a.iter().map(|x| subst(x, key, rest, v)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (text(k), subst(x, key, rest, v))).collect()),
        x => x.clone(),
    }
}

impl Route {
    /// Lightsmith's value -> what the brain stores.
    pub fn to_brain(&self, v: &Value) -> Value { self.map.iter().find(|(a, _)| a == v).map(|(_, b)| b.clone()).unwrap_or_else(|| v.clone()) }
    /// What the brain sends -> Lightsmith's value.
    pub fn from_brain(&self, v: &Value) -> Value { self.map.iter().find(|(_, b)| b == v).map(|(a, _)| a.clone()).unwrap_or_else(|| v.clone()) }

    /// The value in an answer from `self.get`, if it is there.
    pub fn read_from(&self, answer: &Value) -> Option<Value> { dig(answer, &self.read).or(self.absent.as_ref()).map(|v| self.from_brain(v)) }

    /// The body that saves `v`. `current` is the last answer from `self.get`, needed when the route rebuilds a whole
    /// object (`whole`): the change goes onto the current object so nothing else is reset.
    pub fn body(&self, v: &Value, current: Option<&Value>) -> Value {
        let bv = self.to_brain(v);
        let mut body = match &self.write { Some(t) => subst(t, &self.key, &self.rest, &bv), None => nested(&self.key, bv) };
        if let (Some((from, at)), Some(cur)) = (&self.whole, current) {
            if let (Some(base), Some(slot)) = (dig(cur, from).cloned(), dig_mut(&mut body, at)) {
                let mut merged = base;
                merge(&mut merged, slot.clone());
                *slot = merged;
            }
        }
        body
    }

    /// Secrets: whether one is saved, from the answer to the `writeOnly` route.
    pub fn saved_in(&self, answer: &Value) -> Option<bool> {
        let w = self.write_only.as_ref()?;
        dig(answer, w.get("saved")?.as_str()?).and_then(|v| v.as_bool())
    }
    pub fn saved_route(&self) -> Option<String> { self.write_only.as_ref().map(|w| s(w, "get").unwrap_or_else(|| self.get.clone())) }

    /// A select's options from the brain: (value, label) pairs out of the answer to `options.get`.
    pub fn options_from(&self, answer: &Value) -> Option<Vec<(String, String)>> {
        let o = self.options.as_ref()?;
        let items = dig(answer, o.get("path").and_then(|p| p.as_str()).unwrap_or(""))?.as_array()?;
        let text = |v: Option<&Value>| match v { Some(Value::String(x)) => x.clone(), Some(Value::Null) | None => String::new(), Some(x) => x.to_string() };
        Some(items.iter().map(|i| {
            let val = match o.get("value").and_then(|f| f.as_str()) { Some(f) => text(i.get(f)), None => text(Some(i)) };
            let lab = match o.get("label").and_then(|f| f.as_str()) { Some(f) => text(i.get(f)), None => val.clone() };
            (val.clone(), if lab.is_empty() { val } else { lab })
        }).collect())
    }
}

/// Every GET route the catalog needs, once each, in a stable order.
pub fn reads(routes: &Value, keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in keys {
        let r = resolve(routes, k);
        if r.local || r.action.is_some() { continue; }
        for g in [Some(r.get.clone()), r.saved_route(), r.options.as_ref().and_then(|o| s(o, "get"))].into_iter().flatten() {
            if !out.contains(&g) { out.push(g); }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_prefix_and_key_entries_resolve_like_roundtrip_py() {
        let m = json!({ "default": { "get": "/api/settings", "post": "/api/settings" },
            "prefixes": [{ "prefix": "moreTools.", "get": "/api/more-tools", "read": "tools.{rest}", "post": "/api/more-tools", "write": { "set": { "{rest}": "$v" } } }],
            "keys": { "statusJokes": { "map": [[true, false], [false, true]] }, "HF_TOKEN": { "post": "/api/keys", "write": { "name": "{key}", "value": "$v" }, "writeOnly": { "saved": "hfKeySaved" } } } });
        let d = resolve(&m, "updates.autoCheck");
        assert_eq!((d.get.as_str(), d.read.as_str()), ("/api/settings", "updates.autoCheck"));
        assert_eq!(d.body(&json!(true), None), json!({ "updates": { "autoCheck": true } }));
        assert_eq!(d.read_from(&json!({ "updates": { "autoCheck": false } })), Some(json!(false)));
        let p = resolve(&m, "moreTools.calculator");
        assert_eq!((p.rest.as_str(), p.read.as_str()), ("calculator", "tools.calculator"));
        assert_eq!(p.body(&json!(true), None), json!({ "set": { "calculator": true } }));
        let inv = resolve(&m, "statusJokes");
        assert_eq!(inv.body(&json!(true), None), json!({ "statusJokes": false }));
        assert_eq!(inv.read_from(&json!({ "statusJokes": true })), Some(json!(false)));
        let sec = resolve(&m, "HF_TOKEN");
        assert_eq!(sec.body(&json!("x"), None), json!({ "name": "HF_TOKEN", "value": "x" }));
        assert_eq!(sec.saved_in(&json!({ "hfKeySaved": true })), Some(true));
        let w = resolve(&json!({ "keys": { "quietHours.on": { "get": "/api/harness", "post": "/api/harness", "write": { "patch": { "quietHours": { "on": "$v" } } }, "whole": { "from": "quietHours", "at": "patch.quietHours" } } } }), "quietHours.on");
        assert_eq!(w.body(&json!(true), Some(&json!({ "quietHours": { "on": false, "from": "23:00", "to": "06:00" } }))),
                   json!({ "patch": { "quietHours": { "on": true, "from": "23:00", "to": "06:00" } } }));
        let a = resolve(&json!({ "keys": { "style.motion": { "absent": "on" } } }), "style.motion");
        assert_eq!(a.read_from(&json!({ "style": {} })), Some(json!("on")));
        assert_eq!(reads(&m, &["a".into(), "moreTools.x".into(), "HF_TOKEN".into()]), vec!["/api/settings".to_string(), "/api/more-tools".to_string()]);
    }

    #[test]
    fn options_come_from_the_brain_as_pairs() {
        let r = resolve(&json!({ "keys": { "t": { "options": { "get": "/api/themes", "path": "list", "value": "id", "label": "name" } } } }), "t");
        assert_eq!(r.options_from(&json!({ "list": [{ "id": "a", "name": "Alpha" }, { "id": "b" }] })).unwrap(),
                   vec![("a".into(), "Alpha".into()), ("b".into(), "b".into())]);
        assert_eq!(dig(&json!({ "a": [1, { "b": 2 }] }), "a.1.b"), Some(&json!(2)));
        assert_eq!(dig(&json!({ "config": { "llamacpp.port": 8091 } }), "config.llamacpp.port"), Some(&json!(8091)));
        let c = resolve(&shipped(), "llamacpp.port");
        assert_eq!((c.get.as_str(), c.restart), ("/api/core/config", true));
        assert_eq!(c.body(&json!(8092), None), json!({ "llamacpp.port": 8092 }));
    }

    #[test]
    fn the_shipped_map_is_valid_and_names_only_catalog_keys() {
        let m = shipped();
        let cat: Vec<String> = lightsmith_ui::screens::catalog()["settings"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap().to_string()).collect();
        for k in m.get("keys").and_then(|k| k.as_object()).into_iter().flatten().map(|(k, _)| k) { assert!(cat.contains(k), "routes.json names {} which is not in the catalog", k); }
    }
}
