// Group "kit-writes" (cut-over): the changes made in Settings to Bob's saved prompts, the reference shelf and his own
// tools and how-tos, ported from Bob's Node brain.
//
//   POST /api/prompts                 { on } { save } { remove } { move, by } { starters } { pickFile }  (prompts.js)
//   POST /api/refs?name=&kind=&notes=  picture bytes: a picture onto the shelf (refs-routes.js, refs.js add)
//   POST /api/refs/upright?id=        picture bytes: an upright copy swapped in (refs.js replace)
//   POST /api/refs/update             { id, name?, kind?, notes? } (refs.js update)
//   POST /api/refs/delete             { id } (refs.js remove)
//   POST /api/own-kit/{delete,restore,purge}  { kind: 'tool'|'howto', id } (own-kit.js, selftools.js, howtos.js)
//
// The reads (GET /api/prompts, /api/refs, /api/own-kit) are in helpers.rs and refs.rs. Node holds none of these
// files in memory, but saving the prompt switch writes settings, which Node does hold, so the group switches on with
// the others at the cut-over.
//
// Node behaviour kept:
// - The file picker ({ pickFile }) is Electron's (globalThis.bobPick): Lightsmith answers as Node run on its own
//   does, with the words that say to type the file instead.
// - A picture's id is the first 8 characters of a random UUID, and a name already on the shelf gets " (abcd)".
// - The sideways original of a picture turned upright goes to the Recycle Bin (Bob's trash off Windows), or stays
//   beside the new one as <id>-original.<ext> when it can't.
// - Deleting a tool or how-to puts it on the Recently deleted shelf for 30 days; Delete for good sends a tool's
//   folder to the Recycle Bin. The answer carries the panel's view, which first clears tools past their 30 days.

use super::{body, log};
use crate::helpers;
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

// ---- saved prompts (prompts.js, prompt-words.js) ------------------------------------------------------------------

const MAX_PROMPTS: usize = 200;
const ABOUT: &str = "Bob's saved prompts. Type / in the message box to use them. Blanks look like {file}.";

fn prompts_file(cfg: &Value) -> PathBuf {
    Path::new(&js::string_or_empty(get(cfg, "innDir"))).join("saved-prompts.json")
}

/// prompts.js writePrompts: a side file first, then moved over.
fn write_prompts(cfg: &Value, list: Vec<Value>) -> Vec<Value> {
    let f = prompts_file(cfg);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let text = crate::saving::spaced(&json!({ "about": ABOUT, "prompts": list }), 2) + "\n";
    let tmp = PathBuf::from(format!("{}.tmp", f.display()));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
    list
}

/// prompt-words.js savePrompt: the list with the prompt added (or the one with its id changed), or the refusal.
fn save_prompt(list: &[Value], p: &Value) -> Result<Vec<Value>, String> {
    let Some(mut c) = helpers::clean_prompt(p) else { return Err("A prompt needs some words.".into()) };
    let mut out = list.to_vec();
    let id = c["id"].as_str().unwrap_or("").to_string();
    if !id.is_empty() {
        if let Some(i) = out.iter().position(|x| x.get("id") == Some(&json!(id))) {
            out[i] = Value::Object(c);
            return Ok(out);
        }
    }
    if out.len() >= MAX_PROMPTS {
        return Err(format!("That's {MAX_PROMPTS} prompts already. Delete one first."));
    }
    let taken: Vec<Map<String, Value>> = out.iter().filter_map(|x| x.as_object().cloned()).collect();
    c.insert("id".into(), json!(helpers::new_prompt_id(&taken, js::now_ms())));
    out.push(Value::Object(c));
    Ok(out)
}

/// prompt-words.js movePrompt: up (-1) or down (anything else) one place.
fn move_prompt(list: Vec<Value>, id: &str, by: f64) -> Vec<Value> {
    let mut out = list;
    let Some(i) = out.iter().position(|p| p.get("id").and_then(Value::as_str) == Some(id)) else { return out };
    let j = if by < 0.0 { i as i64 - 1 } else { i as i64 + 1 };
    if j < 0 || j as usize >= out.len() {
        return out;
    }
    out.swap(i, j as usize);
    out
}

/// POST /api/prompts.
pub fn post_prompts(b: &Brain, c: &Call) -> Reply {
    if !c.raw.is_empty() && c.body.is_none() {
        return Reply::err(400, "That wasn't readable.");
    }
    let bd = body(c);
    if truthy(bd.get("pickFile")) {
        return Reply::ok(json!({ "path": "", "why": "The file picker only opens in Bob's own window. Type the file instead." }));
    }
    let cfg = b.cfg();
    let mut list = helpers::load_prompts(&cfg);
    if let Some(on) = bd.get("on").and_then(Value::as_bool) {
        let mut s = crate::config::Settings::open(&b.home, &b.machine);
        if let Err(e) = s.save(&json!({ "promptMenu": on })) {
            return Reply::err(500, &e.to_string());
        }
        crate::logbook::log(&s.cfg, "settings", &format!("Saved prompts with /: {} (your click)", if on { "on" } else { "off" }));
    }
    if truthy(bd.get("save")) {
        match save_prompt(&list, &bd["save"]) {
            Ok(l) => list = write_prompts(&cfg, l),
            Err(e) => return Reply::err(400, &e),
        }
    }
    if let Some(id) = bd.get("remove").and_then(Value::as_str) {
        let l: Vec<Value> = list.into_iter().filter(|p| p.get("id").and_then(Value::as_str) != Some(id)).collect();
        list = write_prompts(&cfg, l);
    }
    if let Some(id) = bd.get("move").and_then(Value::as_str) {
        let by = js::number(bd.get("by"));
        let by = if by.is_nan() || by == 0.0 { 1.0 } else { by };
        list = write_prompts(&cfg, move_prompt(list, id, by));
    }
    if bd.get("starters") == Some(&json!(true)) {
        let mut l = list;
        for s in helpers::starters().as_array().unwrap() {
            if !l.iter().any(|x| x.get("name") == s.get("name")) {
                if let Ok(n) = save_prompt(&l, s) {
                    l = n;
                }
            }
        }
        write_prompts(&cfg, l);
    }
    let cfg = b.cfg();
    Reply::ok(json!({ "on": cfg.get("promptMenu") == Some(&json!(true)), "prompts": helpers::load_prompts(&cfg), "starters": helpers::starters(), "canPick": false }))
}

// ---- the reference shelf (refs.js) --------------------------------------------------------------------------------

const KINDS: &[&str] = &["character", "scene", "style", "object", "chat"];
const MAX_BYTES: usize = 15_000_000;
const TOO_BIG: &str = "That picture is too big (15 MB max).";
const NOT_A_PICTURE: &str = "I can only keep PNG, JPEG or WebP pictures.";

fn shelf_dir(b: &Brain) -> PathBuf {
    let d = b.home.inn_dir.join("references");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// RefShelf.list: refs.json, or nothing.
fn shelf_list(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("refs.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

fn shelf_save(dir: &Path, list: &[Value]) {
    let _ = crate::saving::save_json(&dir.join("refs.json"), &Value::Array(list.to_vec()), 2);
}

/// refs.js sniff.
fn sniff(buf: &[u8]) -> Option<&'static str> {
    if buf.len() > 8 && buf[0] == 0x89 && &buf[1..4] == b"PNG" {
        return Some("png");
    }
    if buf.len() > 3 && buf[0] == 0xff && buf[1] == 0xd8 && buf[2] == 0xff {
        return Some("jpg");
    }
    if buf.len() > 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

/// refs.js shape: the picture's size as shown and its EXIF turn, when its header can be read.
fn shape(o: &mut Map<String, Value>, buf: &[u8]) {
    if let Some((w, h, t)) = crate::refs::image_info(buf) {
        o.insert("width".into(), json!(w));
        o.insert("height".into(), json!(h));
        o.insert("turn".into(), json!(t));
    }
}

fn name_lc(r: &Value) -> String {
    js::string_or_empty(r.get("name")).to_lowercase()
}

fn with_url(r: &Value) -> Value {
    let mut o = r.as_object().cloned().unwrap_or_default();
    o.insert("url".into(), json!(format!("/refs/{}", js::string_or_empty(r.get("file")))));
    Value::Object(o)
}

/// `String(q.get(k) || '')`: a query value that is missing or empty is ''.
fn q(c: &Call, k: &str) -> String {
    c.q(k).unwrap_or("").to_string()
}

/// refs.js add.
fn shelf_add(b: &Brain, buf: &[u8], name: &str, kind: &str, notes: &str) -> Result<Value, String> {
    if buf.is_empty() {
        return Err("That picture is empty.".into());
    }
    if buf.len() > MAX_BYTES {
        return Err(TOO_BIG.into());
    }
    let ext = sniff(buf).ok_or(NOT_A_PICTURE)?;
    let dir = shelf_dir(b);
    let mut list = shelf_list(&dir);
    let id = js::slice(&crate::agent::live::new_uuid(), 8);
    let k = if KINDS.contains(&kind) { kind } else { "chat" };
    let mut n = js::slice(js::trim(name), 60);
    if n.is_empty() {
        n = if k == "chat" { format!("Chat picture {}", js::slice(&js::iso_time(js::now_ms()), 16).replace('T', " ")) } else { format!("Untitled {k}") };
    }
    if list.iter().any(|r| name_lc(r) == n.to_lowercase()) {
        n = format!("{n} ({})", &id[..4]);
    }
    let file = format!("{id}.{ext}");
    std::fs::write(dir.join(&file), buf).map_err(|e| e.to_string())?;
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("name".into(), json!(n));
    o.insert("kind".into(), json!(k));
    o.insert("notes".into(), json!(js::slice(notes, 300)));
    o.insert("file".into(), json!(file));
    o.insert("added".into(), json!(js::slice(&js::iso_time(js::now_ms()), 10)));
    shape(&mut o, buf);
    let r = Value::Object(o);
    list.push(r.clone());
    shelf_save(&dir, &list);
    Ok(r)
}

/// POST /api/refs: picture bytes; name, kind and notes in the query.
pub fn post_ref(b: &Brain, c: &Call) -> Reply {
    if c.raw.len() > MAX_BYTES {
        return Reply::err(413, TOO_BIG);
    }
    match shelf_add(b, &c.raw, &q(c, "name"), &q(c, "kind"), &q(c, "notes")) {
        Ok(r) => {
            log(b, "refs", &format!("added {} ({})", js::string_or_empty(r.get("name")), js::string_or_empty(r.get("kind"))));
            Reply::ok(with_url(&r))
        }
        Err(e) => Reply::err(400, &e),
    }
}

/// refs.js replace.
fn shelf_replace(b: &Brain, id: &str, buf: &[u8]) -> Result<Value, String> {
    let ext = sniff(buf).ok_or(NOT_A_PICTURE)?;
    if buf.len() > MAX_BYTES {
        return Err(TOO_BIG.into());
    }
    let dir = shelf_dir(b);
    let mut list = shelf_list(&dir);
    let Some(i) = list.iter().position(|x| x.get("id").and_then(Value::as_str) == Some(id)) else { return Err("No such reference.".into()) };
    let file_now = js::string_or_empty(list[i].get("file"));
    let old = dir.join(&file_now);
    let mut original = "bin".to_string();
    if old.exists() {
        let cfg = b.cfg();
        let binned = !crate::recycle::recycle(b, &cfg, std::slice::from_ref(&old), Some(std::slice::from_ref(&dir))).gone.is_empty();
        if !binned {
            let ext_old = Path::new(&file_now).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            original = format!("{}-original{ext_old}", js::string_or_empty(list[i].get("id")));
            std::fs::rename(&old, dir.join(&original)).map_err(|e| e.to_string())?;
        }
    }
    let file = format!("{}.{ext}", js::string_or_empty(list[i].get("id")));
    std::fs::write(dir.join(&file), buf).map_err(|e| e.to_string())?;
    let r = list[i].as_object_mut().ok_or("No such reference.")?;
    r.insert("file".into(), json!(file));
    r.insert("original".into(), json!(original));
    shape(r, buf);
    let out = list[i].clone();
    shelf_save(&dir, &list);
    Ok(out)
}

/// POST /api/refs/upright?id=: an upright copy of a picture stored on its side.
pub fn post_ref_upright(b: &Brain, c: &Call) -> Reply {
    if c.raw.len() > MAX_BYTES {
        return Reply::err(413, TOO_BIG);
    }
    match shelf_replace(b, &q(c, "id"), &c.raw) {
        Ok(r) => {
            log(b, "refs", &format!("turned {} upright", js::string_or_empty(r.get("name"))));
            Reply::ok(with_url(&r))
        }
        Err(e) => Reply::err(400, &e),
    }
}

/// POST /api/refs/update and /api/refs/delete.
pub fn post_ref_change(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let id = js::string(bd.get("id"));
    let dir = shelf_dir(b);
    let mut list = shelf_list(&dir);
    if c.path == "/api/refs/delete" {
        let Some(i) = list.iter().position(|x| x.get("id").and_then(Value::as_str) == Some(id.as_str())) else { return Reply::ok(json!({ "removed": false })) };
        let _ = std::fs::remove_file(dir.join(js::string_or_empty(list[i].get("file"))));
        list.remove(i);
        shelf_save(&dir, &list);
        return Reply::ok(json!({ "removed": true }));
    }
    let Some(i) = list.iter().position(|x| x.get("id").and_then(Value::as_str) == Some(id.as_str())) else { return Reply::err(400, "No such reference.") };
    if let Some(name) = bd.get("name").and_then(Value::as_str).filter(|n| !js::trim(n).is_empty()) {
        let n = js::slice(js::trim(name), 60);
        if list.iter().any(|x| x.get("id").and_then(Value::as_str) != Some(id.as_str()) && name_lc(x) == n.to_lowercase()) {
            return Reply::err(400, &format!("There's already a reference called {n}."));
        }
        list[i]["name"] = json!(n);
    }
    if let Some(k) = bd.get("kind").and_then(Value::as_str).filter(|k| KINDS.contains(k)) {
        list[i]["kind"] = json!(k);
    }
    if let Some(n) = bd.get("notes").and_then(Value::as_str) {
        list[i]["notes"] = json!(js::slice(n, 300));
    }
    let r = list[i].clone();
    shelf_save(&dir, &list);
    Reply::ok(with_url(&r))
}

// ---- Bob's own tools and how-tos (own-kit.js, selftools.js, howtos.js) --------------------------------------------

fn hands_tables() -> &'static Value {
    &crate::voice::tables()["hands"]
}

fn data_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir")))
}

fn tools_dir(cfg: &Value) -> PathBuf {
    Path::new(&js::string_or_empty(get(cfg, "innDir"))).join("tools")
}

/// selftools.js loadApproved: selftools.json as an object, or nothing.
fn load_approved(cfg: &Value) -> Map<String, Value> {
    std::fs::read_to_string(data_dir(cfg).join("selftools.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn save_approved(cfg: &Value, all: &Map<String, Value>) -> Result<(), String> {
    let _ = std::fs::create_dir_all(data_dir(cfg));
    std::fs::write(data_dir(cfg).join("selftools.json"), crate::saving::spaced(&Value::Object(all.clone()), 1)).map_err(|e| e.to_string())
}

fn is_deleted(a: &Value) -> bool {
    truthy(a.get("deleted"))
}

/// selftools.js removeTool: the folder to the Recycle Bin (or gone), the record dropped.
fn remove_tool(b: &Brain, cfg: &Value, name: &str) -> Result<(), String> {
    let mut all = load_approved(cfg);
    if !all.get(name).is_some_and(|a| truthy(Some(a))) {
        return Err(format!("There's no tool called {name}."));
    }
    let dir = tools_dir(cfg).join(name);
    if dir.exists() {
        crate::recycle::recycle(b, cfg, std::slice::from_ref(&dir), Some(&[tools_dir(cfg)]));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    all.remove(name);
    save_approved(cfg, &all)
}

/// selftools.js sweepDeleted: tools on the shelf past their 30 days go for good.
fn sweep_tools(b: &Brain, cfg: &Value) {
    let now = js::now_ms();
    for (name, a) in load_approved(cfg) {
        if is_deleted(&a) && now - js::number(a.get("deleted")) > crate::hands::KEEP_DELETED_MS {
            let _ = remove_tool(b, cfg, &name);
        }
    }
}

/// howtos.js loadAll: every how-to on file, those past their 30 days on the shelf dropped (and the file saved
/// without them).
fn howtos_all(cfg: &Value) -> Vec<Value> {
    let f = data_dir(cfg).join("howtos.json");
    let Some(list) = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|d| d.get("howtos").and_then(Value::as_array).cloned().unwrap_or_default()) else { return vec![] };
    let keep_ms = js::number(Some(&hands_tables()["howtoKeepMs"]));
    let now = js::now_ms();
    let keep: Vec<Value> = list.iter().filter(|r| !(is_deleted(r) && now - js::number(r.get("deleted")) > keep_ms)).cloned().collect();
    if keep.len() != list.len() {
        howtos_save(cfg, &keep);
    }
    keep
}

/// howtos.js save: the live ones (at most MAX_HOWTOS) first, then the shelf.
fn howtos_save(cfg: &Value, list: &[Value]) {
    let max = js::number(Some(&hands_tables()["maxHowtos"])) as usize;
    let f = data_dir(cfg).join("howtos.json");
    let _ = std::fs::create_dir_all(data_dir(cfg));
    let mut out: Vec<Value> = list.iter().filter(|r| !is_deleted(r)).take(max).cloned().collect();
    out.extend(list.iter().filter(|r| is_deleted(r)).cloned());
    let part = PathBuf::from(format!("{}.part", f.display()));
    if std::fs::write(&part, crate::saving::spaced(&json!({ "howtos": out }), 1)).is_ok() {
        let _ = std::fs::rename(&part, &f);
    }
}

fn id_of(r: &Value) -> &str {
    r.get("id").and_then(Value::as_str).unwrap_or("")
}

/// The three actions on one tool or how-to.
fn own_kit_act(b: &Brain, cfg: &Value, act: &str, bd: &Value) -> Result<Value, String> {
    let kind = js::string_or_empty(bd.get("kind"));
    let id = if truthy(bd.get("id")) { js::string(bd.get("id")) } else { String::new() };
    if !["tool", "howto"].contains(&kind.as_str()) || id.is_empty() {
        return Err("Say which tool or how-to.".into());
    }
    let no_such = || if kind == "tool" { "There's no tool with that name.".to_string() } else { "There's no how-to with that name.".to_string() };
    let done = |name: &str| Ok(json!({ "ok": true, "kind": kind, "id": id, "name": name }));
    let max_tools = js::number(Some(&hands_tables()["maxTools"])) as usize;
    let max_howtos = js::number(Some(&hands_tables()["maxHowtos"])) as usize;
    if kind == "tool" {
        let mut all = load_approved(cfg);
        match act {
            "delete" => {
                if !all.get(&id).is_some_and(|a| truthy(Some(a)) && !is_deleted(a)) {
                    return Err(format!("There's no tool called {id}."));
                }
                all[&id]["deleted"] = js::num(js::now_ms());
                save_approved(cfg, &all)?;
                log(b, "selftools", &format!("deleted {id} (your click; on the shelf 30 days)"));
            }
            "restore" => {
                if !all.get(&id).is_some_and(is_deleted) {
                    return Err(format!("There's no deleted tool called {id}."));
                }
                if all.values().filter(|a| !is_deleted(a)).count() >= max_tools {
                    return Err(format!("I already keep {max_tools} tools, the most I can. Delete one first, then put this one back."));
                }
                if let Some(o) = all[&id].as_object_mut() {
                    o.remove("deleted");
                }
                save_approved(cfg, &all)?;
                log(b, "selftools", &format!("put {id} back (your click)"));
            }
            _ => {
                remove_tool(b, cfg, &id)?;
                log(b, "selftools", &format!("removed {id} for good (your click): folder to the Recycle Bin"));
            }
        }
        return done(&id);
    }
    let mut list = howtos_all(cfg);
    match act {
        "delete" => {
            let Some(i) = list.iter().position(|r| id_of(r) == id && !is_deleted(r)) else { return Err(no_such()) };
            list[i]["deleted"] = js::num(js::now_ms());
            let name = js::string(list[i].get("name"));
            howtos_save(cfg, &list);
            log(b, "howtos", &format!("deleted how-to \"{name}\" (your click; on the shelf 30 days)"));
            done(&name)
        }
        "restore" => {
            let Some(i) = list.iter().position(|r| id_of(r) == id && is_deleted(r)) else { return Err(no_such()) };
            if list.iter().filter(|r| !is_deleted(r)).count() >= max_howtos {
                return Err(format!("I already keep {max_howtos} how-tos, the most I can. Delete one first, then put this one back."));
            }
            if let Some(o) = list[i].as_object_mut() {
                o.remove("deleted");
            }
            let name = js::string(list[i].get("name"));
            howtos_save(cfg, &list);
            log(b, "howtos", &format!("put how-to \"{name}\" back (your click)"));
            done(&name)
        }
        _ => {
            if !list.iter().any(|r| id_of(r) == id && is_deleted(r)) {
                return Err(no_such());
            }
            let i = list.iter().position(|r| id_of(r) == id).unwrap();
            let name = js::string(list[i].get("name"));
            list.remove(i);
            howtos_save(cfg, &list);
            log(b, "howtos", &format!("deleted how-to \"{name}\" for good (your click)"));
            done(&name)
        }
    }
}

/// POST /api/own-kit/delete, /restore and /purge.
pub fn post_own_kit(b: &Brain, c: &Call) -> Reply {
    let act = c.path.rsplit('/').next().unwrap_or("");
    if act == "purge" && !c.local {
        return Reply::err(403, "Delete for good only works on this replicant matrix itself. From the phone you can delete (30 days to put it back) and put back.");
    }
    let cfg = b.cfg();
    match own_kit_act(b, &cfg, act, &body(c)) {
        Ok(did) => {
            sweep_tools(b, &cfg);
            let view = match helpers::own_kit(&cfg, b.machine.os()) {
                Ok(v) => v,
                Err(e) => return Reply::err(400, &e),
            };
            let mut o = did.as_object().cloned().unwrap_or_default();
            o.insert("view".into(), view);
            Reply::ok(Value::Object(o))
        }
        Err(e) => Reply::err(400, &e),
    }
}
