// Bob's brain list as his Get models page and Brains page see it (server.js: shop.catalog), and GET /api/catalog/latest.
//
// The list is laid together the way Node does at start, read fresh on every call:
//   the shipped list (data/catalog.json, Bob's app/catalog.json)
//   + brains made in the Lab and put into Bob (lab-measure.js mergeMadeBrains: inn/bob/lab/made.json)
//   with the newest list from GitHub laid over it while "Auto-update the brain list" is on (catalog-update.js:
//     inn/bob/catalog-latest.json, checked the way Node checks it; brains that need a newer Bob are left out)
//   + brains added by hand from Hugging Face or ModelScope (catalog-added.js mergeAdded: settings catalogAdded).
// The list is fetched on Check now (POST /api/catalog/latest, group "model-writes") and when the switch is turned on
// (POST /api/settings); the daily check stays Node's.

use crate::config::{self, catalog, tables};
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Bob's version label ("1.5.256"), the one catalog-update.js compares minBob with.
pub fn version_label() -> String {
    tables()["version"]["label"].as_str().unwrap_or("").to_string()
}

fn data_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["dataDir"].as_str().unwrap_or(""))
}

/// lab-measure.js madeBrains: the Lab's brains whose file is still here.
pub fn made_brains(cfg: &Value) -> Vec<Value> {
    let f = data_dir(cfg).join("lab").join("made.json");
    let list = js::read_json_strict(&f).unwrap_or(json!([]));
    list.as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| truthy(Some(m)) && truthy(get(m, "id")) && truthy(get(m, "gguf")) && js::exists(Path::new(&js::string(get(m, "gguf")))))
        .collect()
}

/// The shipped list with the Lab's brains (mergeMadeBrains on shop.shipped).
pub fn shipped(cfg: &Value) -> Value {
    let mut c = catalog().clone();
    let have: Vec<String> = c["models"].as_array().map(|a| a.iter().map(|m| js::string(get(m, "id"))).collect()).unwrap_or_default();
    let mut add = Vec::new();
    for m in made_brains(cfg) {
        let id = js::string(get(&m, "id"));
        if have.contains(&id) {
            continue;
        }
        let size = js::number(get(&m, "sizeGB"));
        let mut e = Map::new();
        e.insert("id".into(), m["id"].clone());
        e.insert("family".into(), if truthy(get(&m, "family")) { m["family"].clone() } else { json!("Lab") });
        e.insert("category".into(), if truthy(get(&m, "category")) { m["category"].clone() } else { json!("chat") });
        e.insert("jobs".into(), if truthy(get(&m, "jobs")) { m["jobs"].clone() } else { json!(["bob"]) });
        for k in ["name", "what", "sizeGB"] {
            if let Some(v) = m.get(k) {
                e.insert(k.into(), v.clone());
            }
        }
        e.insert("vramGB".into(), js::num((size + 1.0).ceil()));
        e.insert("license".into(), if truthy(get(&m, "license")) { m["license"].clone() } else { json!("") });
        e.insert("madeInLab".into(), json!(true));
        e.insert("files".into(), json!([]));
        if truthy(get(&m, "refusalsOut")) {
            e.insert("refusalsOut".into(), json!(true));
            e.insert("naughty".into(), json!(m.get("naughty") == Some(&json!(true))));
        }
        add.push(Value::Object(e));
    }
    if let Some(a) = c["models"].as_array_mut() {
        a.extend(add);
    }
    c
}

// ---------------------------------------------------------------- catalog-update.js

pub fn updates_on(cfg: &Value) -> bool {
    cfg.get("catalogUpdates") != Some(&json!(false))
}

fn date_ok(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}
fn ver_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split('.').collect();
    p.len() == 3 && p.iter().zip([3, 3, 5]).all(|(x, n)| !x.is_empty() && x.len() <= n && x.bytes().all(|c| c.is_ascii_digit()))
}
fn id_ok(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) && s.len() <= 64 && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}
fn repo_ok(s: &str) -> bool {
    s.split_once('/').is_some_and(|(a, b)| [a, b].iter().all(|p| !p.is_empty() && p.chars().all(|c| js::word(c) || c == '.' || c == '-')))
}
fn hex_ok(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn pinned_ok(u: &str) -> bool {
    // ^https://huggingface.co/<owner>/<repo>/resolve/<40 hex>/<no ?#space>+$
    let Some(rest) = u.strip_prefix("https://huggingface.co/") else { return false };
    let mut it = rest.splitn(5, '/');
    let (Some(o), Some(r), Some(res), Some(c), Some(f)) = (it.next(), it.next(), it.next(), it.next(), it.next()) else { return false };
    let w = |p: &str| !p.is_empty() && p.chars().all(|c| js::word(c) || c == '.' || c == '-');
    w(o) && w(r) && res == "resolve" && hex_ok(c, 40) && !f.is_empty() && !f.chars().any(|c| c == '?' || c == '#' || js::is_js_space(c))
}

/// cmpVersion for "1.5.255"-style versions.
pub fn cmp_version(a: &str, b: &str) -> std::cmp::Ordering {
    let n = |s: &str| -> Vec<f64> { s.split('.').map(|x| if x.is_empty() { 0.0 } else { js::str_number(x) }).collect() };
    let (x, y) = (n(a), n(b));
    for i in 0..3 {
        let (p, q) = (x.get(i).copied().filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0), y.get(i).copied().filter(|v| *v != 0.0 && !v.is_nan()).unwrap_or(0.0));
        if p != q {
            return if p < q { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
    }
    std::cmp::Ordering::Equal
}

/// needsNewer: this Bob is too old for the entry.
fn needs_newer(m: &Value, version: &str) -> bool {
    truthy(get(m, "minBob")) && !version.is_empty() && ver_ok(version) && cmp_version(version, &js::string(get(m, "minBob"))) == std::cmp::Ordering::Less
}

/// badModel: why one brain in a fetched list can't be used, or ''.
fn bad_model(m: &Value, shipped: Option<&Value>) -> &'static str {
    if !m.is_object() {
        return "not a brain";
    }
    if !id_ok(&js::string(Some(js::or(get(m, "id"), &json!(""))))) {
        return "no proper id";
    }
    match get(m, "name").and_then(Value::as_str) {
        Some(n) if !js::trim(n).is_empty() && js::len16(n) <= 80 => {}
        _ => return "no name",
    }
    if !get(m, "family").and_then(Value::as_str).is_some_and(|f| !js::trim(f).is_empty()) {
        return "no family";
    }
    if !get(m, "category").is_some_and(|c| truthy(Some(c)) && c.is_string()) {
        return "no category";
    }
    if crate::model_safety::entry_blocked(m) {
        return "comes from an uploader known to ship harmful brains";
    }
    let files_of = |v: &Value| v.get("files").filter(|f| truthy(Some(f))).cloned().unwrap_or(json!([]));
    let into_of = |v: &Value| v.get("into").filter(|f| truthy(Some(f))).cloned().unwrap_or(json!(""));
    let same = shipped.is_some_and(|s| files_of(s) == files_of(m) && into_of(s) == into_of(m));
    if m.get("own") == Some(&json!(true)) || (m.get("madeByBob") == Some(&json!(true)) && !(same && shipped.and_then(|s| s.get("madeByBob")) == Some(&json!(true)))) {
        return "claims to be yours or Bob's own";
    }
    if truthy(get(m, "into")) && !same {
        return "wants its own folder";
    }
    if let Some(p) = m.get("published").filter(|p| !p.is_null()) {
        if !p.as_str().is_some_and(date_ok) {
            return "bad release date";
        }
    }
    if let Some(v) = m.get("minBob").filter(|p| !p.is_null()) {
        if !ver_ok(&js::string(Some(v))) {
            return "bad minBob";
        }
    }
    let files = if same { vec![] } else { js::concat_list(Some(&files_of(m))) };
    if !same && files.is_empty() && !truthy(get(m, "ollama")) {
        return "no files";
    }
    for f in &files {
        if !pinned_ok(&js::string(Some(js::or(get(f, "url"), &json!(""))))) {
            return "a file isn't pinned to an exact commit";
        }
        if !(js::is_integer(get(f, "bytes")) && js::number(get(f, "bytes")) > 0.0) {
            return "a file has no size";
        }
        if !hex_ok(&js::string(Some(js::or(get(f, "sha256"), &json!("")))), 64) {
            return "a file has no sha256";
        }
        if let Some(s) = f.get("saveAs").filter(|p| !p.is_null()) {
            let s = js::string(Some(s));
            let ok = s.len() > 5 && s.to_lowercase().ends_with(".gguf") && s[..s.len() - 5].chars().all(|c| js::word(c) || c == '.' || c == '-');
            if !ok {
                return "a file has a strange name";
            }
        }
    }
    ""
}

fn bad_big(b: &Value) -> bool {
    !truthy(Some(b))
        || !id_ok(&js::string(Some(js::or(get(b, "id"), &json!("")))))
        || !get(b, "name").is_some_and(Value::is_string)
        || !repo_ok(&js::string(Some(js::or(get(b, "hf"), &json!("")))))
        || b.get("minBob").filter(|v| !v.is_null()).is_some_and(|v| !ver_ok(&js::string(Some(v))))
}

/// checkList: the fetched list if it passes every check, with the brains for a newer Bob left out.
fn check_list(j: &Value, shipped: &Value, version: &str) -> Option<Value> {
    check_list_why(j, "", shipped, version).ok().map(|(l, _)| l)
}

/// catalog-update.js checkList with its reasons: Ok((list, how many need a newer Bob)) or Err((why, same)).
fn check_list_why(j: &Value, have: &str, shipped: &Value, version: &str) -> Result<(Value, usize), (String, bool)> {
    let Some(models) = j.get("models").and_then(Value::as_array).filter(|_| j.is_object()) else {
        return Err(("That isn't a brain list.".into(), false));
    };
    let updated = js::string(Some(js::or(get(j, "updated"), &json!(""))));
    if !date_ok(&updated) {
        return Err(("The list has no date.".into(), false));
    }
    if !have.is_empty() && updated.as_str() <= have {
        return Err(("Nothing newer than what I have.".into(), true));
    }
    let known = |id: &Value| shipped["models"].as_array().and_then(|a| a.iter().rev().find(|m| m.get("id") == Some(id)));
    for m in models {
        let s = m.get("id").and_then(known);
        let why = bad_model(m, s);
        if !why.is_empty() {
            let id = m.get("id").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "?".into());
            return Err((format!("One brain ({}) didn't pass: {why}. I kept the list I have.", js::slice(&id, 40)), false));
        }
    }
    let big = js::concat_list(get(j, "bigBrains"));
    if big.iter().any(bad_big) {
        return Err(("One of the really big brains didn't pass. I kept the list I have.".into(), false));
    }
    let fits = |x: &&Value| !needs_newer(x, version);
    let kept: Vec<Value> = models.iter().filter(fits).cloned().collect();
    let kept_big: Vec<Value> = big.iter().filter(fits).cloned().collect();
    let skipped = models.len() - kept.len() + big.len() - kept_big.len();
    Ok((json!({ "updated": j["updated"], "models": kept, "bigBrains": kept_big }), skipped))
}

/// CatalogUpdates.saved: the newer list kept in inn/bob/catalog-latest.json, checked, or None.
pub fn saved_latest(cfg: &Value, shipped: &Value) -> Option<Value> {
    let j = js::read_json_strict(&data_dir(cfg).join("catalog-latest.json"))?;
    check_list(&j, shipped, &version_label())
}

/// overlay: the newer list laid over the shipped one by id (added or updated, never removed).
fn overlay(shipped: Value, latest: Option<Value>) -> Value {
    let Some(l) = latest else { return shipped };
    if js::string(get(&l, "updated")) <= js::string(Some(js::or(get(&shipped, "updated"), &json!("")))) {
        return shipped;
    }
    let by_id = |arr: Option<&Value>, add: Option<&Value>| -> Value {
        let mut out = js::concat_list(arr);
        for x in js::concat_list(add) {
            let mut y = x.clone();
            if let Some(o) = y.as_object_mut() {
                o.insert("fromLatest".into(), json!(true));
            }
            match out.iter().position(|o| o.get("id") == x.get("id")) {
                Some(i) => out[i] = y,
                None => out.push(y),
            }
        }
        Value::Array(out)
    };
    let mut c = shipped.clone();
    c["updated"] = l["updated"].clone();
    c["models"] = by_id(shipped.get("models"), l.get("models"));
    c["bigBrains"] = by_id(shipped.get("bigBrains"), l.get("bigBrains"));
    c
}

/// catalog-added.js mergeAdded.
fn merge_added(mut c: Value, cfg: &Value) -> Value {
    let Some(models) = c.get_mut("models").and_then(Value::as_array_mut) else { return c };
    models.retain(|m| m.get("added") != Some(&json!(true)));
    for e in config::clean_added(cfg.get("catalogAdded")) {
        if !models.iter().any(|m| m.get("id") == e.get("id")) {
            models.push(e);
        }
    }
    c
}

/// shop.catalog: the list every brain page reads.
pub fn current(cfg: &Value) -> Value {
    let s = shipped(cfg);
    let latest = if updates_on(cfg) { saved_latest(cfg, &s) } else { None };
    merge_added(overlay(s, latest), cfg)
}

/// friendlyName (server.js): a model id by its catalogue name.
pub fn friendly_name(cat: &Value, id: &str) -> String {
    if id.is_empty() {
        return String::new();
    }
    let hit = cat["models"].as_array().and_then(|a| {
        a.iter().find(|m| {
            let o = m["ollama"].as_str().unwrap_or("");
            m["id"].as_str() == Some(id) || (!o.is_empty() && (o == id || format!("{id}:latest") == o || format!("{o}:latest") == id))
        })
    });
    hit.and_then(|m| m["name"].as_str()).filter(|s| !s.is_empty()).unwrap_or(id).to_string()
}

/// The newest list's address on GitHub (catalog-update.js LIST_URL), and main's copy while that branch isn't out yet.
pub const LIST_URL: &str = "https://raw.githubusercontent.com/MouseWurX/Bob/catalog/catalog.json";
pub const MAIN_URL: &str = "https://raw.githubusercontent.com/MouseWurX/Bob/main/app/catalog.json";
const MAX_BYTES: usize = 4 * 1024 * 1024;

type LastCheck = (f64, Value, String);

/// CatalogUpdates.last: Bob's last check of the list while he runs (when, whether it worked, why), per home.
fn last_checks() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, LastCheck>> {
    static L: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, LastCheck>>> = std::sync::OnceLock::new();
    L.get_or_init(Default::default)
}

/// CatalogUpdates.status.
fn status(cfg: &Value) -> Value {
    let s = shipped(cfg);
    let saved = saved_latest(cfg, &s);
    let (at, ok, why) = last_checks().lock().unwrap().get(&data_dir(cfg)).cloned().unwrap_or((0.0, Value::Null, String::new()));
    json!({
        "on": updates_on(cfg),
        "shipped": js::string(Some(js::or(get(&s, "updated"), &json!("")))),
        "latest": saved.as_ref().map(|l| js::string(get(l, "updated"))).unwrap_or_default(),
        "checkedAt": js::num(at),
        "ok": ok,
        "why": why
    })
}

/// CatalogUpdates.due: updates are on and the last check is more than a day old.
pub fn due(cfg: &Value) -> bool {
    let at = last_checks().lock().unwrap().get(&data_dir(cfg)).map_or(0.0, |l| l.0);
    updates_on(cfg) && js::now_ms() - at > 24.0 * 3600e3
}

/// CatalogUpdates.check (server.js checkList): the newest list read from GitHub through `Outside`, checked, and kept in
/// inn/bob/catalog-latest.json when it passes. { ok, why, same } or { ok, updated, added, why }. The GitHub call has a
/// connect timeout only (Node allows it 20 seconds in all).
pub fn check(b: &Brain, cfg: &Value) -> Value {
    if !updates_on(cfg) {
        return json!({ "ok": false, "why": "off" });
    }
    let key = data_dir(cfg);
    let set = |ok: Value, why: &str| {
        let mut l = last_checks().lock().unwrap();
        let e = l.entry(key.clone()).or_insert((0.0, Value::Null, String::new()));
        e.1 = ok;
        e.2 = why.to_string();
    };
    last_checks().lock().unwrap().entry(key.clone()).or_insert((0.0, Value::Null, String::new())).0 = js::now_ms();
    let fail = |why: String| {
        set(json!(false), &why);
        json!({ "ok": false, "why": why })
    };
    let headers = [("accept".to_string(), "application/json".to_string())];
    let mut res = b.outside.get(LIST_URL, &headers);
    if matches!(&res, Ok(r) if r.status == 404) {
        res = b.outside.get(MAIN_URL, &headers);
    }
    let res = match res {
        Ok(r) => r,
        Err(e) => {
            let low = e.to_lowercase();
            return fail(if low.contains("timeout") || low.contains("timed out") || low.contains("abort") { "GitHub didn't answer in time.".into() } else { e });
        }
    };
    if !(200..300).contains(&res.status) {
        return fail(format!("GitHub answered {}", res.status));
    }
    if js::len16(&res.body) > MAX_BYTES {
        return fail("The list was far too big, so I left it.".into());
    }
    let s = shipped(cfg);
    let mut have: Vec<String> = [js::string(get(&s, "updated")), saved_latest(cfg, &s).map(|l| js::string(get(&l, "updated"))).unwrap_or_default()].into_iter().filter(|x| !x.is_empty()).collect();
    have.sort();
    let have = have.pop().unwrap_or_default();
    let j: Value = match serde_json::from_str(&res.body) {
        Ok(j) => j,
        Err(e) => return fail(format!("The list isn't JSON ({e}).")),
    };
    match check_list_why(&j, &have, &s, &version_label()) {
        Err((why, same)) => {
            set(json!(same), &why);
            json!({ "ok": same, "why": why, "same": same })
        }
        Ok((list, skipped)) => {
            let keep = json!({ "updated": j["updated"], "models": j["models"], "bigBrains": j.get("bigBrains").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([])) });
            if let Err(e) = std::fs::create_dir_all(&key).and_then(|_| std::fs::write(key.join("catalog-latest.json"), crate::saving::compact(&keep))) {
                return fail(e.to_string());
            }
            let known: Vec<&Value> = s["models"].as_array().map(|a| a.iter().filter_map(|m| m.get("id")).collect()).unwrap_or_default();
            let added = list["models"].as_array().map(|a| a.iter().filter(|m| !m.get("id").is_some_and(|id| known.contains(&id))).count()).unwrap_or(0);
            let more = if skipped > 0 { format!(" {skipped} more need a newer Bob.") } else { String::new() };
            let why = format!("Got the list from {}: {added} new {}.{more}", js::string(get(&list, "updated")), if added == 1 { "brain" } else { "brains" });
            set(json!(true), &why);
            json!({ "ok": true, "updated": list["updated"], "added": added, "why": why })
        }
    }
}

/// GET /api/catalog/latest: how the newest brain list stands, with Bob's last check while he runs (none yet: checkedAt
/// 0, as Node answers before its first check a minute and a half after start).
pub fn latest(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(status(&b.cfg()))
}

/// POST /api/catalog/latest: Check now (only from this computer). A cut-over route (group "model-writes").
pub fn check_now(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "this replicant matrix only");
    }
    let cfg = b.cfg();
    let r = check(b, &cfg);
    let mut out = status(&cfg);
    out["result"] = r;
    Reply::ok(out)
}

#[cfg(test)]
mod check_tests {
    use super::*;
    use crate::outside::WebReply;
    use std::time::Duration;

    struct Fake(u16, String);
    impl crate::outside::Outside for Fake {
        fn run(&self, _: &str, _: &[String], _: Duration) -> Option<String> {
            None
        }
        fn get(&self, url: &str, _: &[(String, String)]) -> Result<WebReply, String> {
            assert!(url == LIST_URL || url == MAIN_URL, "only GitHub's list is asked for");
            if self.0 == 404 && url == LIST_URL {
                return Ok(WebReply { status: 404, body: String::new() });
            }
            Ok(WebReply { status: if self.0 == 404 { 200 } else { self.0 }, body: self.1.clone() })
        }
    }

    fn brain_at(dir: &Path, fake: Fake) -> (Brain, Value) {
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        let mut b = Brain::with_machine(home, crate::config::Machine::test());
        b.outside = std::sync::Arc::new(fake);
        let cfg = b.cfg();
        (b, cfg)
    }

    #[test]
    fn check_now_keeps_a_newer_list_and_says_why_otherwise() {
        let dir = std::env::temp_dir().join(format!("ls-cat-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        let (b, cfg) = brain_at(&dir, Fake(404, r#"{"updated":"2999-01-01","models":[]}"#.into()));
        let r = check(&b, &cfg);
        assert_eq!(r, json!({ "ok": true, "updated": "2999-01-01", "added": 0, "why": "Got the list from 2999-01-01: 0 new brains." }));
        let kept = std::fs::read_to_string(data_dir(&cfg).join("catalog-latest.json")).unwrap();
        assert_eq!(kept, r#"{"updated":"2999-01-01","models":[],"bigBrains":[]}"#);
        let st = status(&cfg);
        assert_eq!((st["ok"].clone(), st["latest"].clone()), (json!(true), json!("2999-01-01")));
        let (b, cfg) = brain_at(&dir, Fake(200, r#"{"updated":"2999-01-01","models":[]}"#.into()));
        assert_eq!(check(&b, &cfg), json!({ "ok": true, "why": "Nothing newer than what I have.", "same": true }));
        let (b, cfg) = brain_at(&dir, Fake(500, String::new()));
        assert_eq!(check(&b, &cfg), json!({ "ok": false, "why": "GitHub answered 500" }));
        let (b, cfg) = brain_at(&dir, Fake(200, r#"{"models":[]}"#.into()));
        assert_eq!(check(&b, &cfg)["why"], json!("The list has no date."));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// catalog-removed.js splitRemoved: (what the pages list, the Put back list).
pub fn split_removed(models: Vec<Value>, removed: &Value, in_use: &[String]) -> (Vec<Value>, Vec<Value>) {
    let gone: Vec<Value> = js::concat_list(Some(removed));
    if gone.is_empty() {
        return (models, vec![]);
    }
    let is_gone = |m: &Value| m.get("id").is_some_and(|id| gone.contains(id));
    let used = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|s| in_use.iter().any(|u| u == s));
    let stays = |m: &Value| {
        !is_gone(m) || truthy(get(m, "own")) || matches!(m["status"]["state"].as_str(), Some("installed" | "partial")) || used(m.get("id")) || (truthy(get(m, "ollama")) && used(m.get("ollama")))
    };
    let back = models
        .iter()
        .filter(|m| is_gone(m) && !stays(m))
        .map(|m| json!({ "id": m["id"], "name": m.get("name").cloned().unwrap_or(Value::Null), "sizeGB": m.get("sizeGB").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null) }))
        .collect();
    let keep = models.into_iter().filter(stays).collect();
    (keep, back)
}

/// catalog-added.js sweepAdded, worked out in memory: an added brain that was downloaded once and whose file is gone
/// now leaves the list. Node saves the result in settings.json on GET /api/models; Rust never writes, so until the
/// cut-over this only matters for the brains it would take off (see PORT.md).
pub fn sweep_added(models: &[Value], got: &Value, removed: &Value) -> (Vec<Value>, Vec<Value>) {
    let mut g: Vec<Value> = Vec::new();
    for x in js::concat_list(Some(got)) {
        if !g.contains(&x) {
            g.push(x);
        }
    }
    let mut r: Vec<Value> = Vec::new();
    for x in js::concat_list(Some(removed)) {
        if !r.contains(&x) {
            r.push(x);
        }
    }
    for m in models.iter().filter(|m| m.get("added") == Some(&json!(true))) {
        let id = m["id"].clone();
        let st = m["status"]["state"].as_str();
        if st == Some("installed") && !g.contains(&id) {
            g.push(id.clone());
        }
        if st == Some("missing") && g.contains(&id) {
            g.retain(|x| x != &id);
            if !r.contains(&id) {
                r.push(id);
            }
        }
    }
    let ids: Vec<&Value> = models.iter().filter(|m| m.get("added") == Some(&json!(true))).map(|m| &m["id"]).collect();
    g.retain(|x| ids.contains(&x));
    (g, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        use std::cmp::Ordering::*;
        assert_eq!(cmp_version("1.5.256", "1.5.260"), Less);
        assert_eq!(cmp_version("1.10.0", "1.9.9"), Greater);
        assert_eq!(cmp_version("1.5", "1.5.0"), Equal);
    }

    /// Three pages of MouseWurX's were deleted from Hugging Face (Dec 24 2026): nothing here may download from them, least of all
    /// a Forge plan that would rent a card first.
    #[test]
    fn nothing_downloads_from_the_removed_pages() {
        const GONE: [&str; 3] = ["MouseWurX/35Bob-Bobert", "MouseWurX/28Bob-Riker", "MouseWurX/20Bob-Bill"];
        let list = catalog().to_string();
        assert!(GONE.iter().all(|g| !list.contains(g)));
        assert!(["Bobert 101Bob", "Riker 89Bob", "Bill 77Bob"].iter().all(|n| list.contains(n)), "the Flash-Next cuts stay");
        let plans = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../forge/forge/plans");
        for f in std::fs::read_dir(plans).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "json")) {
            let text = std::fs::read_to_string(f.path()).unwrap();
            assert!(GONE.iter().all(|g| !text.contains(&format!("hf:{g}"))), "{}", f.path().display());
        }
    }

    #[test]
    fn a_fetched_list_must_pin_every_file() {
        let shipped = json!({ "models": [] });
        let good = json!({ "id": "x-1", "name": "X", "family": "F", "category": "chat", "files": [{ "url": format!("https://huggingface.co/a/b/resolve/{}/x.gguf", "0".repeat(40)), "bytes": 5, "sha256": "a".repeat(64) }] });
        assert_eq!(bad_model(&good, None), "");
        let mut loose = good.clone();
        loose["files"][0]["url"] = json!("https://huggingface.co/a/b/resolve/main/x.gguf");
        assert_eq!(bad_model(&loose, None), "a file isn't pinned to an exact commit");
        let list = json!({ "updated": "2027-01-01", "models": [good, { "id": "y", "name": "Y", "family": "F", "category": "chat", "ollama": "y", "minBob": "9.9.9" }] });
        let r = check_list(&list, &shipped, "1.5.256").unwrap();
        assert_eq!(r["models"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_removed_entry_stays_while_it_is_in_use() {
        let models = vec![json!({ "id": "a", "name": "A", "status": { "state": "missing" } }), json!({ "id": "b", "name": "B", "sizeGB": 2, "status": { "state": "missing" } })];
        let (keep, back) = split_removed(models, &json!(["a", "b"]), &["a".to_string()]);
        assert_eq!(keep.len(), 1);
        assert_eq!(back, vec![json!({ "id": "b", "name": "B", "sizeGB": 2 })]);
    }
}
