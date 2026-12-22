// More tools in Settings (Bob's more-tools-routes.js and more-tools.js cleanMoreTools):
//   GET  /api/more-tools   the switches, the email account, calendars and web services (never a password, link or key:
//                          only whether one is saved), and what is ready on this computer
//   POST /api/more-tools   { set: { key: bool } } | { watchHours } | { email: {...} } | { testEmail } | { addCalendar }
//                          | { removeCalendar } | { addApi } | { removeApi } | { removeWatch } | { getPython, ... }
// Changes only from this computer itself.
//
// Passwords, private calendar links and service keys go only into the locked store (Brain::save_key), never into the
// settings; with locked secrets on and no box that opens, the save is refused in words and nothing is written.
// Not here yet, said in plain words when asked: the one-time downloads (Python
// for the sandbox, its packages, the spelling word list). The rest saves as Bob saves it.

use crate::js::{self, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn data() -> &'static Value {
    &crate::agent::self_help::help_data()["moreTools"]
}

/// The switches in Bob's order: (key, label). Labels say what each does, as Lightsmith speaks.
fn switches() -> Vec<(String, String)> {
    data()["switches"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let label = js::string_or_empty(s.get("label")).replacen("Let Bob ", "Let Lightsmith ", 1);
            (js::string_or_empty(s.get("key")), label)
        })
        .collect()
}

pub const EMAIL_KEY: &str = "BOB_EMAIL_PASSWORD";
pub const MAX_CALENDARS: usize = 8;
pub const MAX_APIS: usize = 12;
const WATCH_HOURS: [i64; 5] = [1, 3, 6, 12, 24];
const PYODIDE_VERSION: &str = "314.0.7";
const PYODIDE_BYTES: f64 = 6_488_647.0;
const PYODIDE_NEED: [&str; 5] = ["pyodide.mjs", "pyodide.asm.mjs", "pyodide.asm.wasm", "python_stdlib.zip", "pyodide-lock.json"];
/// py-packages.js: PYODIDE_PACKAGES without typing-extensions and fonttools, then the wheels without et-xmlfile and
/// defusedxml (the names the panel lists).
const PACKAGE_NAMES: [&str; 21] = [
    "numpy", "pandas", "scipy", "matplotlib", "pillow", "sympy", "lxml", "regex", "pyyaml", "beautifulsoup4", "networkx", "jinja2", "svgwrite", "shapely",
    "python-docx", "openpyxl", "python-pptx", "xlsxwriter", "pypdf", "fpdf2", "trimesh",
];
use crate::agent::spell::VERSION as WORD_LIST_VERSION;
/// picture-text.js READERS: the picture text readers, best first.
const READERS: [(&str, &str); 2] = [("glm-ocr", "GLM-OCR"), ("paddleocr-vl-1.6", "PaddleOCR-VL 1.6")];

pub fn calendar_key(id: &str) -> String {
    format!("BOB_CALENDAR_{}", id.to_uppercase())
}
pub fn api_key_name(id: &str) -> String {
    format!("BOB_API_{}", id.to_uppercase())
}

/// clip: control characters as spaces, trimmed, cut.
fn clip(v: Option<&Value>, n: usize) -> String {
    let t: String = js::string_or_empty(v.filter(|x| !x.is_null())).chars().map(|c| if (c as u32) < 0x20 { ' ' } else { c }).collect();
    js::slice(js::trim(&t), n)
}

fn id_of(v: Option<&Value>) -> String {
    let s = js::string_or_empty(v.filter(|x| truthy(Some(x))));
    if (1..=12).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
        s
    } else {
        String::new()
    }
}

/// newId: eight letters and digits.
pub fn new_id() -> String {
    const A: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    crate::agent::live::random_bytes(8).iter().map(|b| A[(*b as usize) % 36] as char).collect()
}

/// cleanBase: a web address someone typed, https only (http only for this computer itself), no user name or
/// password in it, no #part, no slash at the end. "" when it isn't one.
pub fn clean_base(v: &str) -> String {
    let t = js::trim(v);
    let Some((scheme, rest)) = t.split_once("://") else { return String::new() };
    let scheme = scheme.to_ascii_lowercase();
    let rest = rest.split('#').next().unwrap_or("");
    let cut = rest.find(['/', '?']).unwrap_or(rest.len());
    let (auth, tail) = rest.split_at(cut);
    if auth.is_empty() || auth.contains('@') || auth.chars().any(|c| c.is_whitespace()) || tail.chars().any(char::is_whitespace) {
        return String::new();
    }
    let host = auth.to_ascii_lowercase();
    let bare = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { host.split(':').next().unwrap_or("").to_string() };
    let ok = scheme == "https" || (scheme == "http" && matches!(bare.as_str(), "localhost" | "127.0.0.1" | "[::1]"));
    if !ok || bare.is_empty() {
        return String::new();
    }
    let host = host.strip_suffix(":443").filter(|_| scheme == "https").or_else(|| host.strip_suffix(":80").filter(|_| scheme == "http")).unwrap_or(&host).to_string();
    let tail = if tail.is_empty() || tail.starts_with('?') { format!("/{tail}") } else { tail.to_string() };
    let out = format!("{scheme}://{host}{tail}");
    out.strip_suffix('/').map(String::from).unwrap_or(out)
}

/// cleanMoreTools: the one setting More tools keeps, cleaned.
pub fn clean_more_tools(v: Option<&Value>) -> Value {
    let x = v.filter(|v| v.is_object()).cloned().unwrap_or(json!({}));
    let t = data();
    let defaults_v = js::number(t.get("defaultsV"));
    let fresh = js::number(x.get("defaultsV")).partial_cmp(&defaults_v).is_none_or(|o| o == std::cmp::Ordering::Less);
    let mut out = Map::new();
    for (k, _) in switches() {
        let default_on = t["defaultOn"].as_array().is_some_and(|l| l.iter().any(|d| d == k.as_str()));
        let by_brain = t["brainDefaultOn"].get(&k).is_some();
        let v = if crate::agent::self_help::ON_HERE.contains(&k.as_str()) {
            json!(x.get(&k) != Some(&json!(false)))
        } else if default_on {
            json!(fresh || x.get(&k) != Some(&json!(false)))
        } else if by_brain {
            x.get(&k).filter(|v| v.is_boolean()).cloned().unwrap_or(Value::Null)
        } else {
            json!(x.get(&k) == Some(&json!(true)))
        };
        out.insert(k, v);
    }
    out.insert("defaultsV".into(), js::num(defaults_v));
    let port = |k: &str, or: i64| {
        let p = js::number(x.get(k)).round();
        if (1.0..=65535.0).contains(&p) {
            json!(p as i64)
        } else {
            json!(or)
        }
    };
    let host = |k: &str| clip(x.get(k), 120).chars().filter(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '-').collect::<String>();
    out.insert("emailHost".into(), json!(host("emailHost")));
    out.insert("emailPort".into(), port("emailPort", 993));
    out.insert("emailUser".into(), json!(clip(x.get("emailUser"), 160)));
    let folder: String = clip(x.get("emailFolder"), 80).chars().filter(|c| *c != '"' && *c != '\\').collect();
    out.insert("emailFolder".into(), json!(if folder.is_empty() { "INBOX".to_string() } else { folder }));
    out.insert("emailSendHost".into(), json!(host("emailSendHost")));
    out.insert("emailSendPort".into(), port("emailSendPort", 0));
    let cals: Vec<Value> = js::concat_list(x.get("calendars").filter(|v| v.is_array()))
        .iter()
        .map(|c| {
            let id = Some(id_of(c.get("id"))).filter(|s| !s.is_empty()).unwrap_or_else(new_id);
            let name = Some(clip(c.get("name"), 40)).filter(|s| !s.is_empty()).unwrap_or_else(|| "Calendar".into());
            let file = c.get("kind") == Some(&json!("file"));
            json!({ "id": id, "name": name, "kind": if file { "file" } else { "link" }, "file": if file { clip(c.get("file"), 400) } else { String::new() } })
        })
        .filter(|c| c["kind"] == "link" || c["file"] != "")
        .take(MAX_CALENDARS)
        .collect();
    out.insert("calendars".into(), Value::Array(cals));
    let apis: Vec<Value> = js::concat_list(x.get("apis").filter(|v| v.is_array()))
        .iter()
        .map(|a| {
            let id = Some(id_of(a.get("id"))).filter(|s| !s.is_empty()).unwrap_or_else(new_id);
            let name: String = clip(a.get("name"), 40).chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '.' | '-')).collect();
            let header: String = clip(a.get("header"), 60).chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-')).collect();
            let prefix: String = clip(a.get("prefix"), 20).chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '-')).collect();
            json!({ "id": id, "name": name, "base": clean_base(&js::string_or_empty(a.get("base"))), "header": if header.is_empty() { "Authorization".to_string() } else { header }, "prefix": prefix })
        })
        .filter(|a| a["name"] != "" && a["base"] != "")
        .take(MAX_APIS)
        .collect();
    out.insert("apis".into(), Value::Array(apis));
    let wh = js::number(x.get("watchHours"));
    out.insert("watchHours".into(), json!(WATCH_HOURS.iter().find(|h| **h as f64 == wh).copied().unwrap_or(6)));
    Value::Object(out)
}

pub fn more_tools(cfg: &Value) -> Value {
    clean_more_tools(cfg.get("moreTools"))
}

fn agent_dir(cfg: &Value) -> Option<PathBuf> {
    cfg.get("agentDir").and_then(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from)
}

fn pyodide_dir(cfg: &Value) -> Option<PathBuf> {
    agent_dir(cfg).map(|a| a.join(format!("pyodide-{PYODIDE_VERSION}")))
}

/// py-sandbox.js hasPython.
pub fn has_python(cfg: &Value) -> bool {
    pyodide_dir(cfg).is_some_and(|d| PYODIDE_NEED.iter().all(|f| d.join(f).exists()))
}

/// py-packages.js hasPackages.
pub fn has_packages(cfg: &Value) -> bool {
    let Some(d) = pyodide_dir(cfg).filter(|_| has_python(cfg)) else { return false };
    let Some(mark) = js::read_json(&d.join("bob-packages.json")) else { return false };
    mark.get("version") == Some(&json!(PYODIDE_VERSION)) && mark.get("files").and_then(Value::as_array).is_some_and(|f| f.iter().all(|x| d.join(js::string_or_empty(Some(x))).exists()))
}

/// spell.js hasWordList.
pub fn has_word_list(cfg: &Value) -> bool {
    agent_dir(cfg).is_some_and(|a| a.join(format!("word-list-{WORD_LIST_VERSION}")).join("words.txt").exists())
}

/// picture-text.js Reader.pick: the first reader whose brain and picture reader files are both here, by name.
fn reader_here(cfg: &Value) -> String {
    let Some(c) = cfg.as_object() else { return String::new() };
    for (id, name) in READERS {
        if let Some(f) = crate::config::catalog_file_for(c, id) {
            let here = |k: &str| f.get(k).and_then(Value::as_str).is_some_and(|p| !p.is_empty() && Path::new(p).exists());
            if here("gguf") && here("mmproj") {
                return name.to_string();
            }
        }
    }
    String::new()
}

/// Whether a key is saved: the environment's, or one kept in Settings (keys.json; a locked one counts, unopened).
fn key_saved(cfg: &Value, m: &crate::Machine, k: &str) -> bool {
    if m.env(k).is_some_and(|v| !v.is_empty()) {
        return true;
    }
    let f = Path::new(&js::string_or_empty(cfg.get("dataDir"))).join("keys.json");
    js::read_json(&f).is_some_and(|j| j.get(k).and_then(Value::as_str).is_some_and(|s| !s.is_empty()))
}

/// moreToolsView: what the panel shows, with `extra` (note, why, test, error) laid over it.
pub fn view(cfg: &Value, m: &crate::Machine, extra: Map<String, Value>) -> Value {
    let mt = more_tools(cfg);
    let mut out = mt.as_object().cloned().unwrap_or_default();
    let sw: Vec<Value> = switches()
        .into_iter()
        .map(|(k, label)| {
            let on = crate::agent::self_help::tool_on(cfg, &k);
            json!({ "key": k, "label": label, "on": on, "byBrain": mt[k.as_str()].is_null() && on })
        })
        .collect();
    out.insert("switches".into(), Value::Array(sw));
    out.insert("emailPasswordSaved".into(), json!(key_saved(cfg, m, EMAIL_KEY)));
    let cals: Vec<Value> = mt["calendars"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let mut c = c.clone();
            if c["kind"] == "link" {
                c["linkSaved"] = json!(key_saved(cfg, m, &calendar_key(c["id"].as_str().unwrap_or(""))));
            }
            c
        })
        .collect();
    out.insert("calendars".into(), Value::Array(cals));
    let apis: Vec<Value> = mt["apis"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            let mut a = a.clone();
            a["keySaved"] = json!(key_saved(cfg, m, &api_key_name(a["id"].as_str().unwrap_or(""))));
            a
        })
        .collect();
    out.insert("apis".into(), Value::Array(apis));
    out.insert("pythonHere".into(), json!(has_python(cfg)));
    out.insert("packagesHere".into(), json!(has_packages(cfg)));
    out.insert("packageNames".into(), json!(PACKAGE_NAMES));
    out.insert("pythonSize".into(), json!(format!("{:.1} MB", PYODIDE_BYTES / 1_048_576.0)));
    out.insert("sandboxOn".into(), json!(cfg.get("sandboxCode") == Some(&json!(true))));
    out.insert("wordListHere".into(), json!(has_word_list(cfg)));
    out.insert("ffmpegHere".into(), json!(crate::setup::find_ffmpeg(cfg, m).is_some()));
    out.insert("readerHere".into(), json!(reader_here(cfg)));
    out.insert("hearingHere".into(), crate::setup::capabilities(cfg, m).get("hearing").cloned().unwrap_or(json!(false)));
    let watches: Vec<Value> = crate::page_watch::load(cfg)
        .iter()
        .map(|w| {
            json!({
                "id": w.get("id").cloned().unwrap_or(Value::Null), "what": w.get("what").cloned().unwrap_or(Value::Null),
                "url": w.get("url").cloned().unwrap_or(Value::Null), "find": w.get("find").cloned().unwrap_or(Value::Null),
                "part": js::slice(&js::string_or_empty(w.get("part").filter(|p| truthy(Some(p)))), 120),
                "checked": w.get("checked").filter(|c| truthy(Some(c))).cloned().unwrap_or(json!(0)),
                "problem": w.get("problem").filter(|c| truthy(Some(c))).cloned().unwrap_or(json!("")),
            })
        })
        .collect();
    out.insert("watches".into(), Value::Array(watches));
    out.extend(extra);
    Value::Object(out)
}

/// GET /api/more-tools.
pub fn get(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(view(&b.cfg(), &b.machine, Map::new()))
}

/// POST /api/more-tools.
pub fn post(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "More tools can only be changed on this computer itself.");
    }
    let bd = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut out = Map::new();
    let r = (|| -> Result<(), String> {
        let save = |patch: Value| -> Result<(), String> {
            let cfg = b.cfg();
            let mut next = more_tools(&cfg).as_object().cloned().unwrap_or_default();
            next.extend(patch.as_object().cloned().unwrap_or_default());
            let clean = clean_more_tools(Some(&Value::Object(next)));
            let mut s = crate::config::Settings::open(&b.home, &b.machine);
            s.save(&json!({ "moreTools": clean })).map_err(|e| format!("Couldn't save that ({e})."))
        };
        let log = |t: &str| crate::logbook::log(&b.cfg(), "settings", &format!("More tools: {t}"));
        if let Some(set) = bd.get("set").and_then(Value::as_object) {
            let all = switches();
            for (k, v) in set {
                let Some((_, label)) = all.iter().find(|(key, _)| key == k) else { continue };
                let Some(on) = v.as_bool() else { continue };
                if k == "python" && on && b.cfg().get("sandboxCode") != Some(&json!(true)) {
                    out.insert("note".into(), json!("On. It works once \"Code sandbox\" is on too."));
                }
                save(json!({ k: on }))?;
                log(&format!("\"{label}\" switched {}", if on { "on" } else { "off" }));
            }
        }
        if bd.get("watchHours").is_some_and(|v| !v.is_null()) {
            save(json!({ "watchHours": js::num(js::number(bd.get("watchHours"))) }))?;
        }
        if let Some(e) = bd.get("email").filter(|v| v.is_object()) {
            if truthy(b.cfg().get("profileNow")) {
                out.insert("error".into(), json!("Your own email account is in Settings, Online services, Email account."));
            } else {
                let cur = more_tools(&b.cfg());
                let pick = |k: &str, from: &str| e.get(k).filter(|v| !v.is_null()).cloned().unwrap_or_else(|| cur[from].clone());
                save(json!({ "emailHost": pick("host", "emailHost"), "emailPort": pick("port", "emailPort"), "emailUser": pick("user", "emailUser"), "emailFolder": pick("folder", "emailFolder") }))?;
                if let Some(p) = e.get("password").and_then(Value::as_str).filter(|p| !js::trim(p).is_empty()) {
                    b.save_key(EMAIL_KEY, js::trim(p))?;
                    log("email app password saved (locked)");
                }
                if e.get("forgetPassword") == Some(&json!(true)) {
                    b.save_key(EMAIL_KEY, "")?;
                    log("email app password removed");
                }
            }
        }
        if bd.get("testEmail") == Some(&json!(true)) {
            let keys = crate::agent::web::brain_keys(b);
            let mail = crate::agent::mail_read::Mail { cfg: b.cfg(), password: std::sync::Arc::new(move || keys(EMAIL_KEY)), connect: crate::agent::mail_read::real_connect(), now: js::now_ms() as i64, data_dir: b.home.data_dir.clone() };
            let said = match crate::agent::mail_read::list_mail(&mail, 1.0, "", "", 1.0, false) {
                Ok((n, _)) => format!("Connected, read-only. {n} message{} today.", if n == 1 { "" } else { "s" }),
                Err(e) => format!("Not connected: {e}"),
            };
            out.insert("test".into(), json!(said));
        }
        if let Some(cal) = bd.get("addCalendar").filter(|v| v.is_object()) {
            let m = more_tools(&b.cfg());
            let n = m["calendars"].as_array().map_or(0, Vec::len);
            if n >= MAX_CALENDARS {
                return Err(format!("Up to {MAX_CALENDARS} calendars."));
            }
            if !truthy(cal.get("file")) {
                // A web link is private (it opens the whole calendar): it only goes into the locked store.
                let link = js::trim(&js::string_or_empty(cal.get("link"))).to_string();
                let link = if link.to_ascii_lowercase().starts_with("webcal://") || link.to_ascii_lowercase().starts_with("webcals://") { format!("https://{}", link.split_once("://").map(|x| x.1).unwrap_or("")) } else { link };
                if clean_base(&link).is_empty() {
                    return Err("A calendar link starts with https:// or webcal://.".into());
                }
            }
            let id = new_id();
            let mut list = m["calendars"].as_array().cloned().unwrap_or_default();
            if truthy(cal.get("file")) {
                list.push(json!({ "id": id, "name": cal.get("name").cloned().unwrap_or(Value::Null), "kind": "file", "file": js::string(cal.get("file")) }));
            } else {
                let link = js::trim(&js::string_or_empty(cal.get("link"))).to_string();
                let low = link.to_ascii_lowercase();
                let link = if low.starts_with("webcal://") || low.starts_with("webcals://") { format!("https://{}", link.split_once("://").map(|x| x.1).unwrap_or("")) } else { link };
                b.save_key(&calendar_key(&id), &link)?;
                list.push(json!({ "id": id, "name": cal.get("name").cloned().unwrap_or(Value::Null), "kind": "link" }));
            }
            save(json!({ "calendars": list }))?;
            let name = Some(js::string_or_empty(cal.get("name").filter(|n| truthy(Some(n))))).filter(|n| !n.is_empty()).unwrap_or_else(|| "Calendar".into());
            log(&format!("calendar \"{}\" added", js::slice(&name, 40)));
        }
        if let Some(id) = bd.get("removeCalendar").filter(|v| truthy(Some(v))) {
            let list: Vec<Value> = more_tools(&b.cfg())["calendars"].as_array().into_iter().flatten().filter(|c| &c["id"] != id).cloned().collect();
            save(json!({ "calendars": list }))?;
            let _ = b.save_key(&calendar_key(&js::string(Some(id))), "");
            crate::agent::calendar::forget(&js::string(Some(id)));
        }
        if let Some(id) = bd.get("testCalendar").filter(|v| truthy(Some(v))) {
            let m = more_tools(&b.cfg());
            let cal = m["calendars"].as_array().into_iter().flatten().find(|x| x["id"] == *id);
            let keys = crate::agent::web::brain_keys(b);
            let said = match cal.map(|x| crate::agent::calendar::test_one(x, &|n| keys(n), b.fetch.as_ref(), js::now_ms() as i64)) {
                None => "That calendar is gone.".to_string(),
                Some(Ok((name, n))) => format!("{name}: {n} event{} read.", if n == 1 { "" } else { "s" }),
                Some(Err(e)) => format!("It didn't work: {e}"),
            };
            out.insert("test".into(), json!(said));
        }
        if let Some(a) = bd.get("addApi").filter(|v| v.is_object()) {
            let m = more_tools(&b.cfg());
            let mut list = m["apis"].as_array().cloned().unwrap_or_default();
            if list.len() >= MAX_APIS {
                return Err(format!("Up to {MAX_APIS} services."));
            }
            if clean_base(&js::string_or_empty(a.get("base"))).is_empty() {
                return Err("The address must start with https:// (http only for this computer itself).".into());
            }
            let had = list.len();
            let id = new_id();
            list.push(json!({ "id": id, "name": a.get("name"), "base": a.get("base"), "header": a.get("header"), "prefix": a.get("prefix") }));
            let next = clean_more_tools(Some(&json!({ "apis": list })));
            let apis = next["apis"].as_array().cloned().unwrap_or_default();
            if apis.len() == had {
                return Err("A service needs a name (letters and digits) and an address.".into());
            }
            let want = js::trim(&js::string_or_empty(a.get("name"))).to_lowercase();
            if apis.iter().take(had).any(|x| js::string_or_empty(x.get("name")).to_lowercase() == want) {
                return Err("There's already a service with that name.".into());
            }
            let key = a.get("key").and_then(Value::as_str).map(js::trim).filter(|k| !k.is_empty());
            if let Some(k) = key {
                b.save_key(&api_key_name(&id), k)?;
            }
            save(json!({ "apis": apis }))?;
            log(&format!("web service \"{}\" added{}", js::slice(&js::string_or_empty(a.get("name")), 40), if key.is_some() { " (key locked)" } else { "" }));
        }
        if let Some(id) = bd.get("removeApi").filter(|v| truthy(Some(v))) {
            let list: Vec<Value> = more_tools(&b.cfg())["apis"].as_array().into_iter().flatten().filter(|x| &x["id"] != id).cloned().collect();
            save(json!({ "apis": list }))?;
            let _ = b.save_key(&api_key_name(&js::string(Some(id))), "");
        }
        if let Some(id) = bd.get("removeWatch").filter(|v| truthy(Some(v))) {
            crate::page_watch::change(&b.cfg(), |list| {
                list.retain(|w| w.get("id") != Some(id));
                true
            })?;
        }
        if bd.get("getWordList") == Some(&json!(true)) {
            let dir = agent_dir(&b.cfg()).ok_or("There is no folder for the word list.")?;
            crate::agent::spell::get_word_list(&dir, b.fetch.as_ref())?;
        }
        if ["getPython", "getPackages"].iter().any(|k| bd.get(*k) == Some(&json!(true))) {
            return Err("Getting Python for the sandbox or its packages from here isn't in Lightsmith yet.".into());
        }
        Ok(())
    })();
    let cfg = b.cfg();
    match r {
        Ok(()) => Reply::ok(view(&cfg, &b.machine, out)),
        Err(e) => {
            let mut extra = Map::new();
            extra.insert("error".into(), json!(e));
            Reply::json(400, view(&cfg, &b.machine, extra))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brain(tag: &str) -> (PathBuf, Brain) {
        let root = std::env::temp_dir().join(format!("ls-more-tools-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
        let cfg = json!({});
        std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.join("home")), &cfg), crate::Machine::test());
        (root, b)
    }

    #[test]
    fn addresses_are_cleaned_as_new_url_does() {
        assert_eq!(clean_base(" https://API.example.com/v1/ "), "https://api.example.com/v1");
        assert_eq!(clean_base("https://example.com"), "https://example.com");
        assert_eq!(clean_base("https://example.com:443/x#top"), "https://example.com/x");
        assert_eq!(clean_base("http://localhost:8000/api"), "http://localhost:8000/api");
        assert_eq!(clean_base("http://example.com"), "");
        assert_eq!(clean_base("https://me:pw@example.com"), "");
        assert_eq!(clean_base("not an address"), "");
    }

    #[test]
    fn the_setting_is_cleaned_with_the_calculator_on_by_default() {
        let m = clean_more_tools(None);
        assert_eq!(m["calculator"], true);
        assert_eq!(m["email"], false);
        for k in crate::agent::self_help::ON_HERE {
            assert_eq!(m[*k], true, "{k} is on until switched off");
            assert_eq!(clean_more_tools(Some(&json!({ *k: false })))[*k], false, "{k} stays off once switched off");
            assert!(crate::agent::self_help::tool_on(&json!({}), k) && !crate::agent::self_help::tool_on(&json!({ "moreTools": { *k: false } }), k));
        }
        assert!(m["webApi"] == false && !crate::agent::self_help::tool_on(&json!({}), "webApi"), "it sends data out");
        assert_eq!((m["emailPort"].as_i64(), m["emailFolder"].as_str(), m["watchHours"].as_i64()), (Some(993), Some("INBOX"), Some(6)));
        let m = clean_more_tools(Some(&json!({ "defaultsV": 1, "calculator": false, "apis": [{ "id": "a1", "name": "Wea<ther>", "base": "https://w.example/", "header": "X Key!" }, { "name": "no address" }], "watchHours": 12 })));
        assert_eq!(m["calculator"], false, "switched off after the default stays off");
        assert_eq!(m["apis"], json!([{ "id": "a1", "name": "Weather", "base": "https://w.example", "header": "XKey", "prefix": "" }]));
        assert_eq!(m["watchHours"], 12);
    }

    #[test]
    fn passwords_links_and_keys_go_to_the_key_store_only() {
        let (root, b) = brain("keys");
        // Locked secrets switched off: the key store keeps them as they are (still never in the settings).
        std::fs::write(root.join("config.json"), json!({ "lockSecrets": false }).to_string()).unwrap();
        let r = post(&b, &Call::post("/api/more-tools", json!({ "email": { "host": "imap.example.com", "password": " made-up " } })));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["emailPasswordSaved"], true);
        let r = post(&b, &Call::post("/api/more-tools", json!({ "addCalendar": { "name": "Team", "link": "webcal://cal.example/x.ics" } })));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!((r.body["calendars"][0]["kind"].as_str(), r.body["calendars"][0]["linkSaved"].as_bool()), (Some("link"), Some(true)));
        let cal = r.body["calendars"][0]["id"].as_str().unwrap().to_string();
        let r = post(&b, &Call::post("/api/more-tools", json!({ "addApi": { "name": "Weather", "base": "https://w.example", "key": "made-up-key" } })));
        assert_eq!(r.body["apis"][0]["keySaved"], true);
        let api = r.body["apis"][0]["id"].as_str().unwrap().to_string();
        let keys: Value = serde_json::from_str(&std::fs::read_to_string(root.join("home/inn/bob/keys.json")).unwrap()).unwrap();
        assert_eq!(keys[EMAIL_KEY], "made-up");
        assert_eq!(keys[calendar_key(&cal)], "https://cal.example/x.ics");
        assert_eq!(keys[api_key_name(&api)], "made-up-key");
        let settings = std::fs::read_to_string(root.join("home/inn/bob/settings.json")).unwrap_or_default() + &std::fs::read_to_string(root.join("config.json")).unwrap();
        assert!(!settings.contains("made-up") && !settings.contains("cal.example"), "never in the settings");
        post(&b, &Call::post("/api/more-tools", json!({ "removeCalendar": cal, "removeApi": api, "email": { "forgetPassword": true } })));
        let keys: Value = serde_json::from_str(&std::fs::read_to_string(root.join("home/inn/bob/keys.json")).unwrap()).unwrap();
        assert_eq!(keys, json!({}), "removing them takes their keys away");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn switches_save_and_keys_are_never_written_or_shown() {
        let (root, b) = brain("post");
        let r = post(&b, &Call::post("/api/more-tools", json!({ "set": { "email": true, "nope": true, "charts": "yes" } })));
        assert_eq!(r.status, 200, "{}", r.body);
        let sw = |r: &Reply, k: &str| r.body["switches"].as_array().unwrap().iter().find(|s| s["key"] == k).unwrap()["on"].clone();
        assert_eq!(sw(&r, "email"), true);
        assert_eq!(sw(&r, "charts"), false);
        assert_eq!(b.cfg()["moreTools"]["email"], true);
        assert!(r.body["switches"][0]["label"].as_str().unwrap().starts_with("Let Lightsmith "));
        // Locked secrets on (the default) and no box here: refused in words, the password written nowhere.
        let r = post(&b, &Call::post("/api/more-tools", json!({ "email": { "host": "imap.example.com", "user": "me", "password": "made-up" } })));
        assert_eq!(r.status, 400);
        assert!(r.body["error"].as_str().is_some_and(|e| !e.is_empty()), "{}", r.body);
        assert_eq!(r.body["emailHost"], "imap.example.com", "the account details are kept");
        assert_eq!(r.body["emailPasswordSaved"], false);
        let all = std::fs::read_to_string(root.join("home/inn/bob/settings.json")).unwrap_or_default()
            + &std::fs::read_to_string(root.join("config.json")).unwrap()
            + &std::fs::read_to_string(root.join("home/inn/bob/keys.json")).unwrap_or_default();
        assert!(!all.contains("made-up"), "the password is never written down");
        let r = post(&b, &Call::post("/api/more-tools", json!({ "addApi": { "name": "Weather", "base": "https://w.example" } })));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["apis"][0]["keySaved"], false);
        let id = r.body["apis"][0]["id"].clone();
        let r = post(&b, &Call::post("/api/more-tools", json!({ "addApi": { "name": "weather", "base": "https://w2.example" } })));
        assert_eq!(r.body["error"], "There's already a service with that name.");
        let r = post(&b, &Call::post("/api/more-tools", json!({ "removeApi": id })));
        assert_eq!(r.body["apis"], json!([]));
        let mut far = Call::post("/api/more-tools", json!({ "set": { "email": false } }));
        far.local = false;
        assert_eq!(post(&b, &far).status, 403);
        let _ = std::fs::remove_dir_all(&root);
    }
}
