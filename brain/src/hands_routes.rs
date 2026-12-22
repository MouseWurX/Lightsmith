// The Hands page's own clicks (Bob's hands-routes.js), the ones hands.rs and agent/live.rs don't answer yet: the
// Hands settings (the master switch, each Hand, the hard limits, the folders ticked for chat), Stop on a running
// command, Undo of a file job, recipes (save, remove, run now) and connected apps (add, paste a setup, switch, remove,
// check).
//
// As in Bob: Stop works from anywhere the window is open (stopping is always allowed); every other change only on this
// computer itself. A click on the page is the person's own OK, so none of these asks again. Errors answer 409 with
// the reason in plain words.

use crate::agent::{self, Env};
use crate::hands::{self, Cx};
use crate::js::{self, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;

fn tables() -> &'static Value {
    &crate::voice::tables()["hands"]
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn refused_from_afar(c: &Call) -> Option<Reply> {
    (!c.local).then(|| Reply::err(403, "Hands can only be changed on this computer itself."))
}

/// POST /api/hands/pwned { prefix }: the "Check a password safely" box. The window scrambles the password (SHA-1) and
/// sends only the first 5 characters of the scramble; Have I Been Pwned answers with every ending it knows for them, and
/// the window looks for its own. Neither the password nor its whole scramble comes here, and nothing is logged.
pub fn post_pwned(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    let prefix = js::string_or_empty(body(c).get("prefix"));
    if prefix.len() != 5 || !prefix.bytes().all(|x| x.is_ascii_hexdigit()) {
        return Reply::err(409, "A 5-character hash prefix is needed.");
    }
    // Padding: the answer's size says nothing about what was asked.
    let head = [("user-agent".to_string(), "password-check".to_string()), ("add-padding".to_string(), "true".to_string())];
    let cut = crate::outside::Cut::new();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let k = cut.clone();
    std::thread::spawn(move || {
        if rx.recv_timeout(std::time::Duration::from_secs(15)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            k.cut();
        }
    });
    let r = b.fetch.open("GET", &format!("https://api.pwnedpasswords.com/range/{}", prefix.to_uppercase()), &head, &cut).and_then(|mut o| {
        let mut t = String::new();
        std::io::Read::read_to_string(&mut std::io::Read::take(&mut o.body, 4 << 20), &mut t).map_err(|e| e.to_string())?;
        Ok((o.status, t))
    });
    drop(tx);
    match r {
        Ok((200, t)) => Reply::ok(json!({ "range": t })),
        Ok((code, _)) => Reply::err(409, &format!("The password check service answered {code}.")),
        Err(_) => Reply::err(409, "The password check service couldn't be reached."),
    }
}

/// The chat's working details for a Hand's job outside a chat turn (Undo, a recipe run now).
pub(crate) fn env_of(b: &Brain, cfg: &Value) -> Env {
    Env {
        cfg: cfg.clone(),
        home: b.home.clone(),
        os: agent::Os::from_platform(&b.machine.platform),
        home_dir: b.machine.home_dir.display().to_string(),
        ram_total: 0,
        ram_free: 0,
        can: agent::Can::default(),
        max_ctx: None,
        meaning_groups: Vec::new(),
        recalled: String::new(),
        machine: Some(b.machine.clone()),
    }
}

/// `{ ...head, ...handsView(cfg) }`, read fresh after a change.
fn with_view(b: &Brain, mut head: Map<String, Value>) -> Reply {
    let cfg = b.cfg();
    let cx = Cx { cfg: &cfg, m: &b.machine, config_file: b.home.config_file.clone() };
    match hands::view(&cx) {
        Ok(Value::Object(v)) => {
            head.extend(v);
            Reply::ok(Value::Object(head))
        }
        Ok(_) => Reply::ok(Value::Object(head)),
        Err(e) => Reply::err(500, &e),
    }
}

/// brain.saveHands: the Hands settings saved, and the window told.
fn save_hands(b: &Brain, next: &Value) -> Result<(), String> {
    let mut s = crate::config::Settings::open(&b.home, &b.machine);
    s.save(&json!({ "hands": next })).map_err(|e| format!("The Hands settings couldn't be saved: {e}"))?;
    if let Some(d) = b.agent.get() {
        d.broadcast(json!({ "type": "hands", "settings": next }));
    }
    Ok(())
}

fn is_dir(p: &str) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_dir())
}

// ---------------------------------------------------------------- POST /api/hands/settings

/// POST /api/hands/settings { enabled?, free?, today?, limits?, <hand>: { on }?, folders?, readOnlyFolders?,
/// timeoutMin?, sortRules?, eyesCheck?, strictOffline? }. Pasted folder paths are cleaned first; a path that still
/// isn't a folder is named back in `refused`, never dropped quietly.
pub fn post_settings(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    let bd = body(c);
    let cfg = b.cfg();
    let cur = hands::settings(&cfg);
    let mut next = js::spread(Some(&cur));
    for k in ["enabled", "free", "today"] {
        if bd.get(k).is_some() {
            next.insert(k.into(), json!(bd[k] == json!(true)));
        }
    }
    let mut limit_notes = Vec::new();
    if bd.get("limits").is_some_and(Value::is_object) || bd.get("limits").is_some_and(Value::is_array) {
        let mut limits = js::spread(cur.get("limits"));
        for (k, l) in tables()["limits"].as_object().into_iter().flatten() {
            let Some(v) = bd["limits"].get(k) else { continue };
            let on = v != &json!(false);
            limits.insert(k.clone(), json!(on));
            if Some(&json!(on)) != cur["limits"].get(k) {
                let label = js::string_or_empty(l.get("label"));
                limit_notes.push(if on { format!("hard limit \"{label}\" back on") } else { format!("hard limit \"{label}\" switched OFF: {}", js::string_or_empty(l.get("off"))) });
            }
        }
        next.insert("limits".into(), Value::Object(limits));
    }
    for h in tables()["hands"].as_array().into_iter().flatten() {
        let id = js::string_or_empty(h.get("id"));
        if let Some(x) = bd.get(&id).filter(|x| x.is_object() || x.is_array()) {
            if x.get("on").is_some() {
                next.insert(id, json!({ "on": x["on"] == json!(true) }));
            }
        }
    }
    let mut refused: Vec<Value> = Vec::new();
    let mut keep = |list: &Value| -> Value {
        let mut out = Vec::new();
        for f in list.as_array().into_iter().flatten() {
            let f = crate::config::clean_path(f);
            match f.as_str() {
                Some(p) if !p.is_empty() && is_dir(p) => out.push(f.clone()),
                Some(p) if !p.is_empty() => refused.push(json!(p)),
                _ => {}
            }
        }
        Value::Array(out)
    };
    for k in ["folders", "readOnlyFolders"] {
        if let Some(list) = bd.get(k).filter(|v| v.is_array()) {
            let kept = keep(list);
            next.insert(k.into(), kept);
        }
    }
    if let Some(t) = bd.get("timeoutMin") {
        next.insert("timeoutMin".into(), t.clone());
    }
    if let Some(Value::Array(r)) = bd.get("sortRules") {
        next.insert("sortRules".into(), if r.is_empty() { Value::Null } else { Value::Array(r.clone()) });
    }
    if bd.get("eyesCheck").is_some() {
        next.insert("eyesCheck".into(), json!(bd["eyesCheck"] != json!(false)));
    }
    if bd.get("strictOffline").is_some() {
        next.insert("strictOffline".into(), json!(bd["strictOffline"] == json!(true)));
    }
    let clean = crate::config::clean_hands(&Value::Object(next));
    if let Err(e) = save_hands(b, &clean) {
        return Reply::err(409, &e);
    }
    let mut said: Vec<String> = bd
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "limits")
        .map(|(k, v)| match v {
            Value::Object(_) | Value::Null => format!("{k} {}", if v.get("on").is_some_and(|x| truthy(Some(x))) { "on" } else { "off" }),
            _ if k == "enabled" => format!("Hands {}", if truthy(Some(v)) { "on" } else { "off" }),
            _ if k == "free" => format!("work without asking {}", if truthy(Some(v)) { "ON (no approval cards)" } else { "off (asks again)" }),
            _ => k.clone(),
        })
        .collect();
    said.extend(limit_notes);
    crate::logbook::log(&cfg, "hands", &format!("settings: {}", said.join(", ")));
    if !refused.is_empty() {
        // handsView first, then refused (Node's `{ ...handsView(cfg), refused }`).
        let r = with_view(b, Map::new());
        if r.status != 200 {
            return r;
        }
        let mut v = r.body.as_object().cloned().unwrap_or_default();
        v.insert("refused".into(), Value::Array(refused));
        return Reply::ok(Value::Object(v));
    }
    with_view(b, Map::new())
}

// ---------------------------------------------------------------- POST /api/hands/stop and /api/hands/undo

/// POST /api/hands/stop { runId }: stops one running command. Works from anywhere the window is open.
pub fn post_stop(b: &Brain, c: &Call) -> Reply {
    let id = js::string_or_empty(body(c).get("runId"));
    let ok = agent::hands_run::stop_run(&id);
    if ok {
        crate::logbook::log(&b.cfg(), "hands", &format!("Stop pressed on run {id}"));
    }
    Reply::json(if ok { 200 } else { 404 }, json!({ "ok": ok }))
}

/// POST /api/hands/undo { id? }: undoes one file job (the newest not yet undone without an id). The click is the OK.
pub fn post_undo(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    let cfg = b.cfg();
    let env = env_of(b, &cfg);
    let id = body(c).get("id").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    let fx = match agent::files_hand::Fx::new(&env, js::now_ms() as i64, Some(b.outside.as_ref())) {
        Ok(fx) => fx,
        Err(e) => return Reply::err(409, &format!("{e:?}")),
    };
    match agent::files_hand::undo_job(&fx, &id) {
        Ok(u) => {
            let failed = if u.failed.is_empty() { String::new() } else { format!(", {} failed", u.failed.len()) };
            crate::logbook::log(&cfg, "hands", &format!("undo (your click): {}: {} done{failed}", u.label, u.done.len()));
            let mut head = Map::new();
            head.insert("done".into(), json!(u.done));
            head.insert("failed".into(), json!(u.failed));
            head.insert("manual".into(), json!(u.manual));
            with_view(b, head)
        }
        Err(e) => Reply::err(409, &e),
    }
}

// ---------------------------------------------------------------- recipes (hands.js saveRecipe, removeRecipe)

fn recipes_file(cfg: &Value) -> std::path::PathBuf {
    Path::new(&js::string_or_empty(cfg.get("dataDir"))).join("hands-recipes.json")
}

fn write_recipes(cfg: &Value, all: &[Value]) -> Result<(), String> {
    let f = recipes_file(cfg);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    crate::saving::save_json(&f, &Value::Array(all.to_vec()), 1).map_err(|e| e.to_string())
}

/// hands.js saveRecipe: a short plain name, a command the Run Hand would allow, the last 50 kept.
fn save_recipe(b: &Brain, cfg: &Value, save: &Value) -> Result<(), String> {
    let name = js::slice(js::trim(&js::string_or_empty(save.get("name"))), 60);
    if !agent::jsre::test(r"^[\p{L}\p{N} ._'()-]{1,60}$", "u", &name) {
        return Err("Give the recipe a short plain name.".into());
    }
    let cmd = js::string_or_empty(save.get("cmd"));
    let args: Vec<Value> = js::concat_list(save.get("args").filter(|a| truthy(Some(a)))).iter().map(|a| json!(js::string(Some(a)))).collect();
    let cwd = js::string_or_empty(save.get("cwd"));
    let cx = Cx { cfg, m: &b.machine, config_file: b.home.config_file.clone() };
    hands::check_command(&cx, &json!(cmd), &Value::Array(args.clone()), &cwd)?;
    let mut all: Vec<Value> = hands::recipes(cfg).into_iter().filter(|r| js::string(r.get("name")).to_lowercase() != name.to_lowercase()).collect();
    all.push(json!({ "name": name, "cmd": cmd, "args": args, "cwd": cwd, "saved": js::now_ms() as i64 }));
    let from = all.len().saturating_sub(50);
    write_recipes(cfg, &all[from..])
}

/// POST /api/hands/recipes { save: { name, cmd, args, cwd } } or { remove: name }: answers the recipes.
pub fn post_recipes(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    let bd = body(c);
    let cfg = b.cfg();
    if let Some(save) = bd.get("save").filter(|v| truthy(Some(v))) {
        if let Err(e) = save_recipe(b, &cfg, save) {
            return Reply::err(409, &e);
        }
        crate::logbook::log(&cfg, "hands", &format!("recipe saved: {}", js::string(save.get("name"))));
    }
    if let Some(name) = bd.get("remove").filter(|v| truthy(Some(v))) {
        let name = js::string(Some(name));
        let all: Vec<Value> = hands::recipes(&cfg).into_iter().filter(|r| js::string(r.get("name")).to_lowercase() != name.to_lowercase()).collect();
        if let Err(e) = write_recipes(&cfg, &all) {
            return Reply::err(409, &e);
        }
        crate::logbook::log(&cfg, "hands", &format!("recipe removed: {name}"));
    }
    Reply::ok(json!({ "recipes": hands::recipes(&b.cfg()) }))
}

/// POST /api/hands/run-recipe { name }: runs a saved recipe now (the click is the OK). Its output goes to the chat
/// as the Run Hand's live events, each with the recipe's name; Stop on its card reaches it.
pub fn post_run_recipe(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    let cfg = b.cfg();
    if !hands::hand_on(&cfg, "run", b.machine.os()) {
        return Reply::err(409, "The Run Hand is off. Turn on Hands and \"Run programs and scripts\" first.");
    }
    let want = js::string_or_empty(body(c).get("name")).to_lowercase();
    let Some(r) = hands::recipes(&cfg).into_iter().find(|x| js::string(x.get("name")).to_lowercase() == want) else {
        return Reply::err(409, "No recipe with that name.");
    };
    let name = js::string(r.get("name"));
    crate::logbook::log(&cfg, "hands", &format!("recipe \"{name}\" started by your click"));
    let twin = b.twin();
    let _ = std::thread::Builder::new().name("recipe-run".into()).spawn(move || {
        let env = env_of(&twin, &twin.cfg());
        let desk = twin.desk();
        let emit = |ev: Value| {
            let mut ev = ev;
            ev["recipe"] = json!(name);
            desk.broadcast(ev);
        };
        let never = std::sync::atomic::AtomicBool::new(false);
        let said = match agent::hands_run::run(&env, &r, &emit, &never) {
            Ok(Ok(_)) => None,
            Ok(Err(e)) => Some(e),
            Err(e) => Some(format!("{e:?}")),
        };
        if let Some(text) = said {
            desk.broadcast(json!({ "type": "error", "text": text }));
        }
    });
    Reply::ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- connected apps (mcp.js)

const MAX_SERVERS: usize = 20;

/// mcp.js saveServers: each app's environment values locked in the box (lockSecrets, on by default). When the box
/// can't be opened, nothing is written: a key is never written down plain.
fn save_servers(b: &Brain, cfg: &Value, list: &[Value]) -> Result<(), String> {
    let servers: Vec<Value> = list.iter().take(MAX_SERVERS).cloned().collect();
    let lock = cfg.get("lockSecrets") != Some(&json!(false));
    let has_env = servers.iter().any(|s| s["env"].as_object().is_some_and(|e| !e.is_empty()));
    let out = if lock && has_env {
        let bx = b.locked_box();
        if !bx.ready() {
            return Err("The locked box for keys isn't open on this computer, so the app's environment values weren't saved.".into());
        }
        servers
            .into_iter()
            .map(|mut s| {
                if let Some(env) = s["env"].as_object().cloned() {
                    let sealed: Map<String, Value> = env
                        .into_iter()
                        .map(|(k, v)| {
                            let iv: [u8; 12] = agent::live::random_bytes(12).try_into().unwrap();
                            let t = v.as_str().map(|t| bx.seal_with_iv(t, iv).unwrap_or_default()).map(Value::String).unwrap_or(v);
                            (k, t)
                        })
                        .collect();
                    s["env"] = Value::Object(sealed);
                }
                s
            })
            .collect()
    } else {
        servers
    };
    let f = Path::new(&js::string_or_empty(cfg.get("dataDir"))).join("mcp-servers.json");
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    crate::saving::save_json(&f, &json!({ "servers": out }), 1).map_err(|e| e.to_string())
}

/// mcp.js addServer: comes in switched off.
fn add_server(b: &Brain, cfg: &Value, sv: &Value) -> Result<Value, String> {
    let mut list = hands::load_servers(cfg);
    if list.len() >= MAX_SERVERS {
        return Err(format!("That's the most connected apps Lightsmith keeps ({MAX_SERVERS}). Remove one first."));
    }
    let mut seed = js::spread(Some(sv));
    seed.insert("on".into(), json!(false));
    seed.insert("tools".into(), json!([]));
    seed.insert("checked".into(), json!(0));
    seed.insert("error".into(), json!(""));
    let mut c = hands::clean_server(&Value::Object(seed));
    if c["url"] == "" && c["cmd"] == "" {
        return Err("Give either a program to start (like uvx) or an address (like http://127.0.0.1:8000/mcp).".into());
    }
    if truthy(sv.get("url")) && c["url"] == "" {
        return Err("The address must start with http:// or https://.".into());
    }
    c["id"] = json!(hands::unique_id(&list, c["id"].as_str().unwrap_or("app")));
    list.push(c.clone());
    save_servers(b, cfg, &list)?;
    Ok(c)
}

/// mcp.js parseSetup: the mcpServers JSON other apps use (Claude Desktop, Cline, Cursor, VS Code), or OpenCode's "mcp".
pub fn parse_setup(text: &str) -> Result<Vec<Value>, String> {
    let j: Value = serde_json::from_str(js::trim(text)).map_err(|_| "That isn't JSON. Paste the whole block, from the first { to the last }.".to_string())?;
    let pick = |k: &str| j.get(k).filter(|v| truthy(Some(v)));
    let block = pick("mcpServers").or_else(|| pick("servers")).or_else(|| pick("mcp")).or_else(|| pick("mcp.servers")).unwrap_or(&j);
    let Some(block) = block.as_object() else { return Err("No servers found in it. Look for a part called \"mcpServers\".".into()) };
    let mut out = Vec::new();
    for (name, v) in block {
        if !v.is_object() {
            continue;
        }
        let first = |ks: &[&str]| ks.iter().filter_map(|k| v.get(*k)).find(|x| truthy(Some(x))).cloned();
        let url = first(&["url", "serverUrl", "httpUrl"]).or_else(|| v.get("uri").filter(|u| u.is_string()).cloned()).unwrap_or(json!(""));
        let mut cmd = v.get("command").cloned().unwrap_or(Value::Null);
        let mut args = js::concat_list(v.get("args").filter(|a| truthy(Some(a))));
        if let Value::Array(parts) = &cmd {
            let mut a: Vec<Value> = parts.iter().skip(1).cloned().collect();
            a.extend(args);
            args = a;
            cmd = parts.first().cloned().unwrap_or(Value::Null);
        }
        if !truthy(Some(&url)) && !truthy(Some(&cmd)) {
            continue;
        }
        let has_url = truthy(Some(&url));
        out.push(json!({
            "name": name,
            "url": if has_url { url.clone() } else { json!("") },
            "cmd": if has_url { json!("") } else { cmd },
            "args": args,
            "cwd": v.get("cwd").filter(|x| truthy(Some(x))).cloned().unwrap_or(json!("")),
            "env": first(&["env", "environment"]).unwrap_or(json!({})),
        }));
    }
    if out.is_empty() {
        return Err("No servers found in it. Each needs a \"command\" or a \"url\".".into());
    }
    Ok(out)
}

/// POST /api/hands/mcp: { add: { name, cmd, args, cwd } | { name, url } } | { paste: text } | { id, on } |
/// { id, remove: true } | { id, check: true } | { blenderLink: true } | { way3d: "blend" | "mesh" }. New apps come in switched off. Answers { note, ...handsView }.
pub fn post_mcp(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    let bd = body(c);
    let cfg = b.cfg();
    let id = if truthy(bd.get("id")) { js::string(bd.get("id")) } else { String::new() };
    let log = |t: &str| crate::logbook::log(&cfg, "hands", t);
    let note: Result<String, String> = (|| {
        if let Some(add) = bd.get("add").filter(|v| truthy(Some(v))) {
            let s = add_server(b, &cfg, add)?;
            let name = js::string(s.get("name"));
            log(&format!("connected app added (switched off): {name}"));
            return Ok(format!("Added {name}, switched off. Press Check to see if Lightsmith can reach it, then switch it on."));
        }
        if let Some(text) = bd.get("paste").and_then(Value::as_str) {
            let mut names = Vec::new();
            for sv in parse_setup(text)? {
                // Each one read fresh, so each gets its own id.
                let s = add_server(b, &b.cfg(), &sv)?;
                names.push(js::string(s.get("name")));
            }
            log(&format!("connected apps added from a pasted setup (switched off): {}", names.join(", ")));
            return Ok(format!("Added {}, switched off. Press Check on each, then switch on the ones you want.", names.join(", ")));
        }
        if truthy(bd.get("blenderLink")) {
            let (note, list) = agent::blender::install_and_connect(&cfg, &b.machine, b.outside.as_ref())?;
            save_servers(b, &cfg, &list)?;
            log(&format!("Blender add-on: {note}"));
            return Ok(note);
        }
        if let Some(way) = bd.get("way3d").and_then(Value::as_str) {
            agent::blender::set_way(&cfg, way)?;
            log(&format!("3D in Blender: {way}"));
            return Ok(if way == "mesh" { "3D in Blender is built as meshes now.".into() } else { "3D in Blender is built by smooth blend now.".into() });
        }
        if !id.is_empty() && truthy(bd.get("remove")) {
            agent::mcp_hand::stop_server(&id);
            let list: Vec<Value> = hands::load_servers(&cfg).into_iter().filter(|x| x["id"] != json!(id)).collect();
            save_servers(b, &cfg, &list)?;
            log(&format!("connected app removed: {id}"));
            return Ok("Removed.".into());
        }
        if !id.is_empty() && bd.get("on").is_some() {
            let on = bd["on"] == json!(true);
            let mut list = hands::load_servers(&cfg);
            let Some(s) = list.iter_mut().find(|x| x["id"] == json!(id)) else { return Err("No connected app with that name.".into()) };
            s["on"] = json!(on);
            if !on {
                agent::mcp_hand::stop_server(&id);
            }
            save_servers(b, &cfg, &list)?;
            log(&format!("connected app {id} switched {}", if on { "on" } else { "off" }));
            return Ok(if on { "On. Lightsmith still asks before each step.".into() } else { "Off. Lightsmith stopped it if it was running.".into() });
        }
        if !id.is_empty() && truthy(bd.get("check")) {
            let env = env_of(b, &cfg);
            let stop = std::sync::atomic::AtomicBool::new(false);
            let way = agent::mcp_hand::Real;
            let mx = agent::mcp_hand::Mx::new(&env, &way, &stop).map_err(|e| format!("{e:?}"))?;
            let r = agent::mcp_hand::check_server(&mx, &id)?;
            return Ok(match r {
                Ok((n, _)) => {
                    log(&format!("connected app {id} checked: {n} tools"));
                    format!("Reached it: {n} tool{}.", if n == 1 { "" } else { "s" })
                }
                Err(why) => {
                    log(&format!("connected app {id} checked: {why}"));
                    format!("Couldn't reach it: {why}")
                }
            });
        }
        Ok(String::new())
    })();
    match note {
        Ok(note) => {
            let mut head = Map::new();
            head.insert("note".into(), json!(note));
            with_view(b, head)
        }
        Err(e) => Reply::err(409, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Machine;

    struct Home {
        root: std::path::PathBuf,
        b: Brain,
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn home(tag: &str) -> Home {
        let root = std::env::temp_dir().join(format!("ls-hands-routes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
        std::fs::create_dir_all(root.join("home/work")).unwrap();
        let cfg = json!({ "lockSecrets": false });
        std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.join("home")), &cfg), Machine::test());
        Home { root, b }
    }

    fn far(mut c: Call) -> Call {
        c.local = false;
        c
    }

    #[test]
    fn settings_tick_folders_switch_hands_and_name_what_isnt_a_folder() {
        let h = home("settings");
        let work = js::ps(&h.root.join("home/work"));
        let r = post_settings(&h.b, &Call::post("/api/hands/settings", json!({ "enabled": true, "files": { "on": true }, "folders": [format!("\u{202a}\"{work}\""), js::ps(&h.root.join("nope"))] })));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["settings"]["enabled"], true);
        assert_eq!(r.body["settings"]["files"]["on"], true);
        assert_eq!(r.body["settings"]["folders"], json!([work]), "the pasted path is cleaned");
        assert_eq!(r.body["refused"], json!([js::ps(&h.root.join("nope"))]));
        // A hard limit off and back on, and the time limit.
        let r = post_settings(&h.b, &Call::post("/api/hands/settings", json!({ "limits": { "recycleOnly": false }, "timeoutMin": 30 })));
        assert_eq!(r.body["settings"]["limits"]["recycleOnly"], false);
        assert_eq!(r.body["settings"]["timeoutMin"], 30);
        assert!(r.body.get("refused").is_none());
        assert_eq!(h.b.cfg()["hands"]["folders"], json!([work]), "saved in the settings");
        let book = std::fs::read_to_string(h.root.join("home/inn/logbook.md")).unwrap_or_default();
        assert!(book.contains("settings: Hands on, files on, folders"), "{book}");
        assert!(book.contains("hard limit \"Recycle Bin only\" switched OFF"), "{book}");
        assert_eq!(post_settings(&h.b, &far(Call::post("/api/hands/settings", json!({ "enabled": false })))).status, 403);
    }

    #[test]
    fn recipes_are_saved_checked_and_removed() {
        let h = home("recipes");
        let work = js::ps(&h.root.join("home/work"));
        post_settings(&h.b, &Call::post("/api/hands/settings", json!({ "enabled": true, "run": { "on": true }, "folders": [work] })));
        let r = post_recipes(&h.b, &Call::post("/api/hands/recipes", json!({ "save": { "name": "!!", "cmd": "echo", "cwd": work } })));
        assert_eq!((r.status, r.body["error"].as_str()), (409, Some("Give the recipe a short plain name.")));
        let r = post_recipes(&h.b, &Call::post("/api/hands/recipes", json!({ "save": { "name": " Say hi ", "cmd": "echo", "args": "hi", "cwd": work } })));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["recipes"][0]["name"], "Say hi");
        assert_eq!(r.body["recipes"][0]["args"], json!(["hi"]));
        let r = post_recipes(&h.b, &Call::post("/api/hands/recipes", json!({ "remove": "say HI" })));
        assert_eq!(r.body["recipes"], json!([]));
        let r = post_run_recipe(&h.b, &Call::post("/api/hands/run-recipe", json!({ "name": "nope" })));
        assert_eq!((r.status, r.body["error"].as_str()), (409, Some("No recipe with that name.")));
    }

    #[test]
    fn a_recipe_needs_the_run_hand() {
        let h = home("run-off");
        let r = post_run_recipe(&h.b, &Call::post("/api/hands/run-recipe", json!({ "name": "x" })));
        assert_eq!(r.status, 409);
        assert!(r.body["error"].as_str().unwrap().starts_with("The Run Hand is off."));
    }

    #[test]
    fn stop_answers_404_for_no_such_run_and_works_from_afar() {
        let h = home("stop");
        let r = post_stop(&h.b, &far(Call::post("/api/hands/stop", json!({ "runId": "nope" }))));
        assert_eq!((r.status, &r.body), (404, &json!({ "ok": false })));
    }

    #[test]
    fn undo_puts_a_moved_file_back() {
        let h = home("undo");
        let work = h.root.join("home/work");
        std::fs::write(work.join("b.txt"), "x").unwrap();
        let (from, to) = (js::ps(&work.join("a.txt")), js::ps(&work.join("b.txt")));
        let journal = json!([{ "id": "j1", "at": 1, "label": "Rename a.txt", "steps": [{ "op": "move", "from": from, "to": to }] }]);
        std::fs::write(h.root.join("home/inn/bob/hands-journal.json"), journal.to_string()).unwrap();
        let r = post_undo(&h.b, &Call::post("/api/hands/undo", json!({})));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["done"], json!([format!("Moved back: {from}")]));
        assert!(work.join("a.txt").exists() && !work.join("b.txt").exists());
        let r = post_undo(&h.b, &Call::post("/api/hands/undo", json!({ "id": "j1" })));
        assert_eq!((r.status, r.body["error"].as_str()), (409, Some("That job was already undone.")));
        let r = post_undo(&h.b, &Call::post("/api/hands/undo", json!({ "id": "nope" })));
        assert_eq!(r.body["error"], "No file job with that id.");
    }

    #[test]
    fn connected_apps_come_in_off_switch_and_go() {
        let h = home("mcp");
        let r = post_mcp(&h.b, &Call::post("/api/hands/mcp", json!({ "add": { "name": "Docs", "url": "http://127.0.0.1:9/mcp" } })));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["note"], "Added Docs, switched off. Press Check to see if Lightsmith can reach it, then switch it on.");
        assert_eq!(r.body["mcp"]["servers"][0]["on"], false);
        let r = post_mcp(&h.b, &Call::post("/api/hands/mcp", json!({ "paste": "{\"mcpServers\":{\"Docs\":{\"command\":[\"uvx\",\"docs-mcp\"],\"env\":{\"TOKEN\":\"made-up\"}}}}" })));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["mcp"]["servers"][1]["id"], "docs-2", "a second Docs gets its own id");
        assert_eq!(r.body["mcp"]["servers"][1]["args"], json!(["docs-mcp"]));
        assert_eq!(r.body["mcp"]["servers"][1]["env"], json!(["TOKEN"]), "only the names are shown");
        let r = post_mcp(&h.b, &Call::post("/api/hands/mcp", json!({ "paste": "not json" })));
        assert_eq!(r.status, 409);
        let r = post_mcp(&h.b, &Call::post("/api/hands/mcp", json!({ "id": "docs", "on": true })));
        assert_eq!(r.body["mcp"]["servers"][0]["on"], true);
        let r = post_mcp(&h.b, &Call::post("/api/hands/mcp", json!({ "id": "docs", "remove": true })));
        assert_eq!(r.body["note"], "Removed.");
        assert_eq!(r.body["mcp"]["servers"].as_array().unwrap().len(), 1);
        assert_eq!(post_mcp(&h.b, &Call::post("/api/hands/mcp", json!({ "id": "gone", "on": true }))).status, 409);
        assert_eq!(post_mcp(&h.b, &far(Call::post("/api/hands/mcp", json!({ "id": "docs-2", "remove": true })))).status, 403);
    }

    #[test]
    fn app_keys_are_never_written_down_plain_when_the_box_is_shut() {
        let h = home("mcp-box");
        let mut cfg: Value = serde_json::from_str(&std::fs::read_to_string(h.root.join("config.json")).unwrap()).unwrap();
        cfg["lockSecrets"] = json!(true);
        std::fs::write(h.root.join("config.json"), cfg.to_string()).unwrap();
        let r = post_mcp(&h.b, &Call::post("/api/hands/mcp", json!({ "add": { "name": "Keyed", "cmd": "uvx", "env": { "TOKEN": "made-up" } } })));
        assert_eq!(r.status, 409, "{}", r.body);
        let saved = std::fs::read_to_string(h.root.join("home/inn/bob/mcp-servers.json")).unwrap_or_default();
        assert!(!saved.contains("made-up"));
    }

    #[test]
    fn setups_from_other_apps_are_read() {
        let l = parse_setup(r#"{"mcp":{"blend":{"command":["uvx","blender-mcp"]},"web":{"url":"http://127.0.0.1:8000/mcp"},"none":{}}}"#).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0]["cmd"], "uvx");
        assert_eq!(l[1]["url"], "http://127.0.0.1:8000/mcp");
        assert_eq!(parse_setup("[]").unwrap_err(), "No servers found in it. Look for a part called \"mcpServers\".");
        assert_eq!(parse_setup("{}").unwrap_err(), "No servers found in it. Each needs a \"command\" or a \"url\".");
    }
}
