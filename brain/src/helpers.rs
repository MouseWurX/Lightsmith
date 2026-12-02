// Bob's own kit and small keepsakes, read from his files: GET /api/howtos (howtos.js list), GET /api/own-kit
// (own-kit.js ownKitView: the tools and how-tos Bob made, and the Recently deleted shelf) and GET
// /api/adventure/journey/trophies (adventure-journey.js loadTrophies). The fixed lists come from Bob's source through
// brain/tools/rest-tables.mjs.

use crate::hands;
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;

fn data(cfg: &Value, f: &str) -> std::path::PathBuf {
    Path::new(&js::string_or_empty(get(cfg, "dataDir"))).join(f)
}

fn without_vec(r: &Value) -> Value {
    let mut o = r.as_object().cloned().unwrap_or_default();
    o.remove("vec");
    Value::Object(o)
}

/// howtos.js loadAll: every how-to on file, those past their 30 days on the shelf left out (Node also writes the file
/// without them; this only reads). Err is the TypeError Node answers 500 with for an entry that is null.
fn load_all(cfg: &Value) -> Result<Vec<Value>, String> {
    let keep = js::number(Some(&hands_tables()["howtoKeepMs"]));
    let list = js::read_json_strict(&data(cfg, "howtos.json")).filter(|d| !d.is_null()).and_then(|d| d.get("howtos").and_then(Value::as_array).cloned()).unwrap_or_default();
    let now = js::now_ms();
    let mut out = vec![];
    for r in list {
        if r.is_null() {
            return Err("Cannot read properties of null (reading 'deleted')".into());
        }
        if truthy(r.get("deleted")) && now - js::number(r.get("deleted")) > keep {
            continue;
        }
        out.push(r);
    }
    Ok(out)
}

fn hands_tables() -> &'static Value {
    &crate::voice::tables()["hands"]
}

/// `b.x || b.y || 0` as a number, for the sorts.
fn first_num(r: &Value, keys: &[&str]) -> f64 {
    for k in keys {
        if truthy(r.get(*k)) {
            return js::number(r.get(*k));
        }
    }
    0.0
}

/// howtos.js list: the live how-tos, most recently used (or made) first.
pub fn howtos_list(cfg: &Value) -> Result<Vec<Value>, String> {
    let mut list: Vec<Value> = load_all(cfg)?.into_iter().filter(|r| !truthy(r.get("deleted"))).map(|r| without_vec(&r)).collect();
    list.sort_by(|a, b| first_num(b, &["lastUsed", "made"]).partial_cmp(&first_num(a, &["lastUsed", "made"])).unwrap_or(std::cmp::Ordering::Equal));
    Ok(list)
}

/// howtos.js deletedList: the shelf, newest delete first, with the day each goes for good.
pub fn howtos_shelf(cfg: &Value) -> Result<Vec<Value>, String> {
    let keep = js::number(Some(&hands_tables()["howtoKeepMs"]));
    let mut list: Vec<Value> = load_all(cfg)?
        .into_iter()
        .filter(|r| truthy(r.get("deleted")))
        .map(|r| {
            let mut o = without_vec(&r);
            o["goneAt"] = js::num(js::number(r.get("deleted")) + keep);
            o
        })
        .collect();
    list.sort_by(|a, b| js::number(b.get("deleted")).partial_cmp(&js::number(a.get("deleted"))).unwrap_or(std::cmp::Ordering::Equal));
    Ok(list)
}

/// GET /api/howtos.
pub fn get_howtos(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    match howtos_list(&cfg) {
        Ok(list) => Reply::ok(json!({ "on": cfg.get("howtos") == Some(&json!(true)), "howtos": list })),
        Err(e) => Reply::err(500, &e),
    }
}

/// own-kit.js ownKitView.
pub fn own_kit(cfg: &Value, os: &str) -> Result<Value, String> {
    let tools = hands::list_tools(cfg, false);
    let shelf_tools = hands::list_tools(cfg, true);
    let howtos = howtos_list(cfg)?;
    let shelf_howtos = howtos_shelf(cfg)?;
    let mut deleted: Vec<Value> = shelf_tools
        .iter()
        .map(|t| {
            let mut o = Map::new();
            o.insert("kind".into(), json!("tool"));
            o.insert("id".into(), t["name"].clone());
            o.insert("name".into(), t["name"].clone());
            o.insert("what".into(), t["what"].clone());
            for (k, v) in t.as_object().unwrap() {
                o.insert(k.clone(), v.clone());
            }
            Value::Object(o)
        })
        .collect();
    for r in &shelf_howtos {
        let mut o = Map::new();
        o.insert("kind".into(), json!("howto"));
        for k in ["id", "name"] {
            if let Some(v) = r.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
        o.insert("what".into(), js::or(r.get("when"), &json!("")).clone());
        match r.get("steps") {
            Some(Value::Array(a)) => {
                o.insert("steps".into(), json!(a.len()));
            }
            Some(Value::String(t)) => {
                o.insert("steps".into(), json!(js::len16(t)));
            }
            Some(Value::Null) | None => return Err(format!("Cannot read properties of {} (reading 'length')", if r.get("steps").is_some() { "null" } else { "undefined" })),
            _ => {}
        }
        for k in ["deleted", "goneAt"] {
            if let Some(v) = r.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
        deleted.push(Value::Object(o));
    }
    deleted.sort_by(|a, b| js::number(b.get("deleted")).partial_cmp(&js::number(a.get("deleted"))).unwrap_or(std::cmp::Ordering::Equal));
    Ok(json!({
        "tools": tools, "howtos": howtos, "maxTools": hands_tables()["maxTools"], "maxHowtos": hands_tables()["maxHowtos"],
        "makerOn": hands::hand_on(cfg, "maker", os), "howtosOn": cfg.get("howtos") == Some(&json!(true)),
        "deleted": deleted,
    }))
}

/// GET /api/own-kit.
pub fn get_own_kit(b: &Brain, _c: &Call) -> Reply {
    match own_kit(&b.cfg(), b.machine.os()) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(500, &e),
    }
}

/// journey-rules.js cleanTrophy.
fn clean_trophy(t: &Value) -> Option<Value> {
    let (Some(id), Some(name)) = (t.get("id").and_then(Value::as_str), t.get("name").and_then(Value::as_str)) else { return None };
    let tables = &crate::voice::tables()["journey"];
    let s = |v: Option<&Value>, n: usize| js::slice(&js::string_or_empty(v).replace(['<', '>'], ""), n);
    let s_str = |v: &str, n: usize| js::slice(&v.replace(['<', '>'], ""), n);
    let pick = |k: &str, list: &str, d: &str| match t.get(k) {
        Some(v) if tables[list].as_array().unwrap().contains(v) => v.clone(),
        _ => json!(d),
    };
    let when = match t.get("when").and_then(Value::as_str) {
        Some(w) if crate::agent::jsre::test(r"^\d{4}-\d\d-\d\d$", "", w) => w.to_string(),
        _ => String::new(),
    };
    Some(json!({ "id": s_str(id, 80), "name": s_str(name, 80), "what": s(t.get("what"), 200), "shape": pick("shape", "trophyShapes", "cup"), "style": pick("style", "styleIds", "fantasy"), "story": s(t.get("story"), 80), "when": when }))
}

/// adventure-journey.js loadTrophies: the trophies kept, cleaned, the newest 500.
pub fn trophies(cfg: &Value) -> Vec<Value> {
    let dir = Some(js::string_or_empty(get(cfg, "dataDir"))).filter(|d| !d.is_empty()).unwrap_or(".".into());
    let f = Path::new(&dir).join("adventures").join("journey-trophies.json");
    let list = js::read_json(&f).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let out: Vec<Value> = list.iter().filter_map(clean_trophy).collect();
    let max = crate::voice::tables()["journey"]["maxTrophies"].as_u64().unwrap_or(500) as usize;
    out[out.len().saturating_sub(max)..].to_vec()
}

/// GET /api/adventure/journey/trophies.
pub fn get_trophies(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(json!({ "trophies": trophies(&b.cfg()) }))
}
