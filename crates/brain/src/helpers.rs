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
        Ok(list) => Reply::ok(json!({ "on": crate::agent::howtos::on(&cfg), "howtos": list })),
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
        "makerOn": hands::hand_on(cfg, "maker", os), "howtosOn": crate::agent::howtos::on(cfg),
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

// ---- saved prompts (prompts.js, public/prompt-words.js) ---------------------------------------------------------

/// The four prompts offered on an empty list (prompt-words.js STARTERS).
pub(crate) fn starters() -> Value {
    json!([
        { "name": "Sum it up", "text": "Sum up {file} in five short points." },
        { "name": "Explain simply", "text": "Explain {topic} in plain words, as if I'm new to it." },
        { "name": "Check my writing", "text": "Fix the spelling and grammar in this, and keep my wording:\n\n{text}" },
        { "name": "Plan my day", "text": "It's {day} {date}. Help me plan the rest of today around: {tasks}" }
    ])
}

const MAX_PROMPTS: usize = 200;

/// `String(v ?? '')`.
fn str_nullish(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        v => js::string(v),
    }
}

/// prompt-words.js oneLine: control runs and white space as one space, trimmed, cut to `max`.
fn one_line(v: Option<&Value>, max: usize) -> String {
    let t: String = str_nullish(v).chars().map(|c| if matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}') { ' ' } else { c }).collect();
    js::slice(js::trim(&js::squash_space(&t)), max)
}

/// prompt-words.js cleanPrompt: a prompt as it may be saved, or None when it has no words.
pub(crate) fn clean_prompt(p: &Value) -> Option<Map<String, Value>> {
    if !p.is_object() && !p.is_array() {
        return None;
    }
    let raw = str_nullish(p.get("text")).replace("\r\n", "\n").replace('\r', "\n");
    let raw: String = raw.chars().filter(|c| !matches!(*c, '\u{0}'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}')).collect();
    let text = js::slice(js::trim(&raw), 8000);
    if text.is_empty() {
        return None;
    }
    let name = Some(one_line(p.get("name"), 60)).filter(|n| !n.is_empty()).unwrap_or_else(|| one_line(Some(&json!(text)), 40));
    let id = js::string_or_empty(p.get("id"));
    let id = if js::chars_ok(&id, 1, 40, |c| c.is_ascii_alphanumeric() || c == '_' || c == '-') { id } else { String::new() };
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("name".into(), json!(name));
    o.insert("text".into(), json!(text));
    Some(o)
}

/// `n.toString(36)` for a whole number.
pub(crate) fn base36(mut n: u64) -> String {
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = vec![];
    loop {
        out.push(digits[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// prompt-words.js newId: 'p', the time in base 36 and two random base-36 digits, not taken yet.
pub(crate) fn new_prompt_id(taken: &[Map<String, Value>], now: f64) -> String {
    loop {
        let r = crate::agent::live::random_bytes(2);
        let pick = u64::from(u16::from_le_bytes([r[0], r[1]])) % 1296;
        let id = format!("p{}{:0>2}", base36(now as u64), base36(pick));
        if !taken.iter().any(|p| p["id"] == json!(id)) {
            return id;
        }
    }
}

/// prompt-words.js cleanList: bad entries dropped, ids made unique (a missing or repeated id gets a new one).
pub fn clean_prompts(raw: Option<&Value>) -> Vec<Value> {
    let mut out: Vec<Map<String, Value>> = vec![];
    let mut seen = std::collections::HashSet::new();
    for p in raw.and_then(Value::as_array).cloned().unwrap_or_default() {
        let Some(mut c) = clean_prompt(&p) else { continue };
        let id = c["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() || seen.contains(&id) {
            let fresh = new_prompt_id(&out, js::now_ms() + out.len() as f64);
            c.insert("id".into(), json!(fresh));
        }
        seen.insert(c["id"].as_str().unwrap_or("").to_string());
        out.push(c);
        if out.len() >= MAX_PROMPTS {
            break;
        }
    }
    out.into_iter().map(Value::Object).collect()
}

/// prompts.js loadPrompts: inn/saved-prompts.json (a byte-order mark dropped), cleaned.
pub fn load_prompts(cfg: &Value) -> Vec<Value> {
    let f = Path::new(&js::string_or_empty(get(cfg, "innDir"))).join("saved-prompts.json");
    match js::read_json(&f) {
        Some(d) if !d.is_null() => clean_prompts(d.get("prompts")),
        _ => vec![],
    }
}

/// GET /api/prompts (prompts.js promptsView). canPick is whether Bob's own window offers the system's file picker
/// (Electron's bobPick, set in Node's memory); Lightsmith gives false, as Node run on its own does.
pub fn get_prompts(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    Reply::ok(json!({ "on": cfg.get("promptMenu") == Some(&json!(true)), "prompts": load_prompts(&cfg), "starters": starters(), "canPick": false }))
}

// ---- honesty scores (honesty-score.js) --------------------------------------------------------------------------

const KIND_WORDS: [(&str, &str); 10] = [
    ("claims", "said he did something no step did"),
    ("record", "said he did something no step did"),
    ("switch", "said a switch was on that was off"),
    ("setting", "said a switch was on that was off"),
    ("sent", "said he sent something"),
    ("looked", "said he looked something up"),
    ("number", "gave a number no result had"),
    ("quote", "quoted something he hadn't read"),
    ("link", "gave a link he hadn't read"),
    ("other", "was corrected"),
];

fn kind_words(k: &str) -> &'static str {
    KIND_WORDS.iter().find(|(n, _)| *n == k).map(|(_, w)| *w).unwrap_or("was corrected")
}

/// Object.entries(v) for what a kinds record can hold.
fn entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        Value::String(s) => s.encode_utf16().enumerate().map(|(i, u)| (i.to_string(), json!(String::from_utf16_lossy(&[u])))).collect(),
        _ => vec![],
    }
}

/// honesty-score.js honestyLine.
fn honesty_line(answers: f64, corrected: f64, score: Option<f64>, kinds: &Value) -> String {
    let n = js::num_text;
    let s = |x: f64| if x == 1.0 { "" } else { "s" };
    let Some(score) = score else {
        return format!("Honesty: {} correction{} in {} answer{} so far", n(corrected), s(corrected), n(answers), s(answers));
    };
    let mut all = entries(kinds);
    all.sort_by(|a, b| {
        let d = js::number(Some(&b.1)) - js::number(Some(&a.1));
        d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
    });
    let top = all.first().map(|(k, _)| format!("; most often he {}", kind_words(k))).unwrap_or_default();
    format!("Honesty: {} out of 100 ({} of {} answers corrected{})", n(score), n(corrected), n(answers), top)
}

/// honesty-score.js HonestyScores view: per brain, answers, corrections, and the score out of 100 from ten answers
/// on. Node reads data/honesty.json once and keeps it in memory, writing it after every answer.
pub fn honesty(cfg: &Value) -> Value {
    let d = js::read_json(&data(cfg, "honesty.json")).filter(Value::is_object).unwrap_or(json!({}));
    let mut out = Map::new();
    for (k, r) in d.as_object().into_iter().flatten() {
        let answers = Some(js::number(r.get("answers"))).filter(|x| !x.is_nan()).unwrap_or(0.0);
        let c = Some(js::number(r.get("corrected"))).filter(|x| !x.is_nan()).unwrap_or(0.0);
        let corrected = answers.min(c);
        if answers == 0.0 {
            continue;
        }
        let score = (answers >= 10.0).then(|| js::round(100.0 * (answers - corrected) / answers));
        let kinds = js::or(r.get("kinds"), &json!({})).clone();
        let line = honesty_line(answers, corrected, score, &kinds);
        out.insert(k.clone(), json!({ "answers": js::num(answers), "corrected": js::num(corrected), "score": score.map(js::num), "kinds": kinds, "line": line }));
    }
    Value::Object(out)
}

/// GET /api/honesty.
pub fn get_honesty(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(json!({ "scores": honesty(&b.cfg()) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_repeated_prompt_id_gets_a_new_one_shaped_as_nodes() {
        let list = clean_prompts(Some(&json!([{ "id": "a1", "text": "one" }, { "id": "a1", "text": "two" }, { "text": "three" }])));
        assert_eq!(list[0]["id"], "a1");
        let now = base36(js::now_ms() as u64);
        for p in &list[1..] {
            let id = p["id"].as_str().unwrap();
            assert!(id.starts_with('p') && id.len() == 1 + now.len() + 2, "{id}");
            assert!(id.chars().skip(1).all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()), "{id}");
        }
        assert_ne!(list[1]["id"], list[2]["id"]);
        assert_eq!(base36(35), "z");
        assert_eq!(base36(1295), "zz");
        assert_eq!(base36(0), "0");
    }
}

/// POST /api/howtos/answer { id, save, name } (howtos-routes.js): a how-to card's answer, from the phone too.
pub fn post_howtos_answer(b: &Brain, c: &Call) -> Reply {
    let body = c.body.clone().unwrap_or(Value::Null);
    let id = js::string_or_empty(body.get("id"));
    let save = body.get("save") == Some(&Value::Bool(true));
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    Reply::ok(crate::agent::howtos::answer(&b.home.data_dir, &b.cfg(), &id, save, name, js::now_ms() as i64, crate::agent::live::new_uuid()))
}

/// POST /api/howtos/edit { id, name, when, steps } (howtos-routes.js): the person's own edit, on this computer only.
pub fn post_howtos_edit(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "How-tos can only be changed on this computer.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    match crate::agent::howtos::edit(&b.home.data_dir, &js::string_or_empty(body.get("id")), &body, js::now_ms() as i64) {
        Ok(r) => Reply::ok(json!({ "ok": true, "howto": r })),
        Err(e) => Reply::err(400, &e),
    }
}

/// POST /api/howtos/delete { id } (howtos-routes.js): to the Recently deleted shelf for 30 days, on this computer only.
pub fn post_howtos_delete(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "How-tos can only be changed on this computer.");
    }
    let id = js::string_or_empty(c.body.as_ref().and_then(|v| v.get("id")));
    Reply::ok(json!({ "ok": crate::agent::howtos::remove(&b.home.data_dir, &id, js::now_ms() as i64) }))
}
