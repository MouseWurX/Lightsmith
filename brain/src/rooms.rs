// The rooms' reads: GET /api/coding-agents (coding-agents.js CodingAgents.view with hooksConnected), the email account,
// and where a saved key is looked for (rent_key). Telegram and Discord are in bots/.

use crate::js::{self, get};
use crate::{Brain, Call, Machine, Reply};
use crate::secret_box::LockedBox;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- keys

/// secret-box.js savedKey: a key saved in Settings (keys.json), opened with Bob's locked box; "" when it isn't
/// there or the box can't open it.
fn saved(cfg: &Value, bx: &LockedBox, name: &str) -> String {
    crate::secret_box::saved_key(Path::new(&js::string_or_empty(get(cfg, "dataDir"))), bx, name)
}

/// rental.js envFileVars: ~/.config/bob/env on Mac and Linux ("NAME=value" lines, export allowed, quotes taken off).
fn env_file(m: &Machine, name: &str) -> Option<String> {
    if m.platform == "win32" {
        return None;
    }
    let t = std::fs::read(m.home_dir.join(".config").join("bob").join("env")).ok()?;
    let t = String::from_utf8_lossy(&t);
    let mut found = None;
    for line in t.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let l = line.trim_start_matches(js::is_js_space);
        let l = l.strip_prefix("export").filter(|r| r.starts_with(js::is_js_space)).map(|r| r.trim_start_matches(js::is_js_space)).unwrap_or(l);
        let Some((k, v)) = l.split_once('=') else { continue };
        let k = k.trim_end_matches(js::is_js_space);
        if !(3..=64).contains(&k.len()) || !k.starts_with(|c: char| c.is_ascii_uppercase()) || !k.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') {
            continue;
        }
        if k == name {
            let v = js::trim(v);
            let v = ['"', '\''].iter().find_map(|q| v.strip_prefix(*q).and_then(|r| r.strip_suffix(*q)).filter(|_| v.len() >= 2)).unwrap_or(v);
            found = Some(v.to_string()); // a later line wins, as in Node's object
        }
    }
    found
}

/// rental.js rentKeyEnv()[name] (with cloud.js keyEnv inside it), for the owner: BOB_RENT_KEYS or BOB_KEYS narrow it
/// for test Bobs; otherwise the environment, then the locked store, then ~/.config/bob/env, then the locked store
/// again. Windows also reads the user's saved environment from the registry when the key isn't in Bob's own
/// environment; Rust reads only the environment Bob started with (unproven in our lab, as we have yet to test on
/// Windows).
pub fn rent_key(cfg: &Value, m: &Machine, bx: &LockedBox, name: &str) -> String {
    let rent = m.env("BOB_RENT_KEYS").unwrap_or("");
    let keys = m.env("BOB_KEYS").unwrap_or("");
    if rent.is_empty() && keys == "store" {
        return saved(cfg, bx, name);
    }
    let mode = if !rent.is_empty() { rent } else if keys == "env" { "env" } else { "" };
    let data = Path::new(cfg.get("dataDir").and_then(Value::as_str).unwrap_or(""));
    if crate::people::current(data).is_some() && !crate::people::OWNER_KEYS.contains(&name) {
        return saved(cfg, bx, name); // a person's own keys only (secret-box.js keyValue)
    }
    let env = m.env(name).filter(|v| !v.is_empty()).map(str::to_string);
    match mode {
        "off" => return String::new(),
        "env" => return env.unwrap_or_default(),
        _ => {}
    }
    if let Some(v) = env {
        return v;
    }
    // keyEnv's own savedKey (not on Windows, where it reads the registry first), ~/.config/bob/env, savedKey again.
    let s = saved(cfg, bx, name);
    if !s.is_empty() {
        return s;
    }
    env_file(m, name).unwrap_or_default()
}

// ---------------------------------------------------------------- Coding agents (coding-agents.js)

pub(crate) const MAX_AGENTS: usize = 12;
pub(crate) const SAID_MAX: usize = 20000;
pub(crate) const LOG_LINES: usize = 200;
const STATES: [&str; 6] = ["idle", "working", "needs-you", "done", "failed", "stopped"];
pub(crate) const HOOK_EVENTS: [&str; 4] = ["UserPromptSubmit", "Notification", "Stop", "SessionEnd"];
pub(crate) const HOOK_MARK: &str = "/api/coding-agents/hook";

/// KINDS: id, name, maker, the program.
pub(crate) const KINDS: [(&str, &str, &str, &str); 6] = [
    ("claude", "Claude Code", "Anthropic", "claude"),
    ("codex", "Codex", "OpenAI", "codex"),
    ("gemini", "Gemini CLI", "Google", "gemini"),
    ("qwen", "Qwen Code", "Alibaba", "qwen"),
    ("opencode", "OpenCode", "SST", "opencode"),
    ("custom", "Another program", "", ""),
];

/// KINDS[k] as Node looks it up: Bob's six kinds, and the names every object inherits (KINDS.toString and the like),
/// which Node takes for a kind too. Some(name) is what `KINDS[k]?.name` gives (None where it is undefined).
pub(crate) fn kind_of(k: &str) -> Option<Option<String>> {
    if let Some(&(_, name, _, _)) = KINDS.iter().find(|x| x.0 == k) {
        return Some(Some(name.into()));
    }
    match k {
        "constructor" => Some(Some("Object".into())),
        "hasOwnProperty" | "isPrototypeOf" | "propertyIsEnumerable" | "toLocaleString" | "toString" | "valueOf" | "__defineGetter__" | "__defineSetter__" | "__lookupGetter__" | "__lookupSetter__" => Some(Some(k.into())),
        "__proto__" => Some(None),
        _ => None,
    }
}

/// coding-agents.js plain: control characters, <, > and " taken out, trimmed, at most n.
pub(crate) fn plain(v: Option<&Value>, n: usize) -> String {
    let s: String = js::string_or_empty(v).chars().filter(|c| !(('\u{0}'..='\u{1f}').contains(c) || matches!(c, '<' | '>' | '"'))).collect();
    js::slice(js::trim(&s), n)
}

/// Runs of characters outside `keep` as one '-'.
fn dashes(s: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::new();
    let mut run = false;
    for c in s.chars() {
        if keep(c) {
            out.push(c);
            run = false;
        } else if !run {
            out.push('-');
            run = true;
        }
    }
    out
}

/// coding-agents.js cleanName.
pub(crate) fn clean_name(v: Option<&Value>) -> String {
    let s = dashes(&js::string_or_empty(v).to_lowercase(), |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    let s = s.trim_start_matches(|c: char| !c.is_ascii_lowercase()).trim_end_matches('-');
    js::slice(s, 32)
}

/// coding-agents.js cleanAccount.
pub(crate) fn clean_account(v: Option<&Value>) -> String {
    let s = dashes(&js::string_or_empty(v).to_lowercase(), |c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let s = s.strip_prefix('-').unwrap_or(&s);
    let s = s.strip_suffix('-').unwrap_or(s);
    js::slice(s, 30)
}

/// The last n UTF-16 units (String.prototype.slice(-n)).
pub(crate) fn tail(s: &str, n: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().collect();
    String::from_utf16_lossy(&u[u.len().saturating_sub(n)..])
}

/// /^[a-f0-9]{12}$/.test(v), which reads v as text.
fn id_like(v: Option<&Value>) -> bool {
    let s = match v {
        None => "undefined".to_string(),
        v => js::string(v),
    };
    s.len() == 12 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Twelve hex characters (crypto.randomBytes(6)).
pub(crate) fn new_id() -> String {
    crate::agent::live::random_bytes(6).iter().map(|b| format!("{b:02x}")).collect()
}

/// coding-agents.js cleanAgent, or None for an entry Node drops.
pub(crate) fn clean_agent(a: &Value) -> Option<Value> {
    let o = a.as_object()?;
    let kind = o.get("kind").filter(|k| !k.is_null()).map(|k| js::string(Some(k)))?;
    kind_of(&kind)?;
    let name = clean_name(o.get("name"));
    if name.is_empty() {
        return None;
    }
    let st = o.get("state").and_then(Value::as_str).filter(|s| STATES.contains(s));
    let working = st == Some("working");
    let state = match st {
        Some("working") => "stopped",
        Some(s) => s,
        None => "idle",
    };
    let log: Vec<Value> = match o.get("log") {
        Some(Value::Array(l)) => {
            let all: Vec<String> = l.iter().map(|x| js::slice(&js::string(Some(x)), 500)).collect();
            all[all.len().saturating_sub(LOG_LINES)..].iter().map(|s| json!(s)).collect()
        }
        _ => vec![],
    };
    // Number(x) || 0.
    let num = |k: &str| {
        let n = js::number(o.get(k));
        if n.is_nan() {
            json!(0)
        } else {
            js::num(n)
        }
    };
    Some(json!({
        "id": if id_like(o.get("id")) { o["id"].clone() } else { json!(new_id()) },
        "name": name,
        "kind": o["kind"],
        "folder": js::slice(&js::string_or_empty(o.get("folder")), 500),
        "edits": o.get("edits") == Some(&Value::Bool(true)),
        "account": clean_account(o.get("account")),
        "owner": plain(o.get("owner"), 30),
        "then": if id_like(o.get("then")) { o["then"].clone() } else { json!("") },
        "state": state,
        "why": if working { "Bob was closed while it worked. Ask it again to carry on.".to_string() } else { plain(o.get("why"), 300) },
        "asked": js::slice(&js::string_or_empty(o.get("asked")), 8000),
        "said": tail(&js::string_or_empty(o.get("said")), SAID_MAX),
        "session": plain(o.get("session"), 100),
        "log": log,
        "at": num("at"),
        "runs": num("runs"),
    }))
}

/// coding-agents.js cleanStore.
pub fn clean_store(j: &Value) -> Value {
    let custom = match j.get("custom") {
        Some(c @ (Value::Object(_) | Value::Array(_))) => {
            let args: Vec<Value> = match c.get("args") {
                Some(Value::Array(a)) => a.iter().take(20).map(|x| json!(js::slice(&js::string(Some(x)), 200))).collect(),
                _ => vec![],
            };
            json!({ "cmd": plain(c.get("cmd"), 300), "args": args })
        }
        _ => json!({ "cmd": "", "args": [] }),
    };
    let mut agents: Vec<Value> = match j.get("agents") {
        Some(Value::Array(a)) => a.iter().filter_map(clean_agent).take(MAX_AGENTS).collect(),
        _ => vec![],
    };
    let mut seen: Vec<String> = vec![];
    for a in agents.iter_mut() {
        let mut name = a["name"].as_str().unwrap_or("").to_string();
        while seen.contains(&name) {
            name = format!("{}-{}", js::slice(&name, 29), seen.len());
        }
        seen.push(name.clone());
        a["name"] = json!(name);
    }
    let hash = j.get("hookHash").and_then(Value::as_str).filter(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))).unwrap_or("");
    json!({
        "on": j.get("on") == Some(&Value::Bool(true)),
        "handOff": j.get("handOff") == Some(&Value::Bool(true)),
        "claudeStatus": j.get("claudeStatus") == Some(&Value::Bool(true)),
        "hookHash": hash,
        "custom": custom,
        "agents": agents,
    })
}

/// coding-agents.js findOnPath with Node's environment: a name with a slash is checked as it is; otherwise each PATH
/// folder, on Windows with each PATHEXT ending (and the bare name only for .exe, .cmd, .bat or .com).
pub fn find_on_path(m: &Machine, name: &str) -> Option<PathBuf> {
    let n = js::trim(name);
    if n.is_empty() {
        return None;
    }
    if n.contains(['/', '\\']) {
        // Node checks it from its own working folder; a relative one is unproven in our lab, as we have yet to test.
        return Path::new(n).is_file().then(|| PathBuf::from(n));
    }
    let win = m.os() == "win";
    let path = m.env("PATH").filter(|p| !p.is_empty()).or_else(|| m.env("Path")).unwrap_or("");
    let dirs = path.split(if win { ';' } else { ':' }).map(|d| d.strip_prefix('"').unwrap_or(d)).map(|d| d.strip_suffix('"').unwrap_or(d)).filter(|d| !d.is_empty());
    let mut exts = vec![String::new()];
    if win {
        let pe = m.env("PATHEXT").filter(|p| !p.is_empty()).unwrap_or(".COM;.EXE;.BAT;.CMD");
        exts.extend(pe.split(';').map(str::to_lowercase).filter(|e| !e.is_empty()));
    }
    let low = n.to_lowercase();
    let runnable = [".exe", ".cmd", ".bat", ".com"].iter().any(|e| low.ends_with(e));
    for d in dirs {
        for e in &exts {
            if win && e.is_empty() && !runnable {
                continue;
            }
            let f = Path::new(d).join(format!("{n}{e}"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// coding-agents.js claudeSettingsFile: CLAUDE_CONFIG_DIR, else ~/.claude, then settings.json.
pub(crate) fn claude_settings_file(m: &Machine) -> PathBuf {
    match m.env("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        Some(d) => Path::new(d).join("settings.json"),
        None => m.home_dir.join(".claude").join("settings.json"),
    }
}

/// `x.some(f)` on what Node has there: None where Node throws (no such method, or a property read on null).
fn some(x: Option<&Value>, f: impl Fn(&Value) -> Option<bool>) -> Option<bool> {
    match x {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Some(false),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Some(false),
        Some(Value::String(s)) if s.is_empty() => Some(false),
        Some(Value::Array(a)) => {
            for v in a {
                if f(v)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        _ => None,
    }
}

/// A property read on a value from JSON: None where Node throws (null).
fn prop<'a>(v: &'a Value, k: &str) -> Option<Option<&'a Value>> {
    match v {
        Value::Null => None,
        Value::Object(o) => Some(o.get(k)),
        _ => Some(None),
    }
}

/// coding-agents.js hooksConnected: Bob's hook is in every one of Claude Code's four events.
pub fn hooks_connected(file: &Path) -> bool {
    let Ok(t) = std::fs::read(file) else { return false };
    let t = String::from_utf8_lossy(&t);
    let Ok(d) = serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)) else { return false };
    let Some(hooks) = prop(&d, "hooks") else { return false };
    let ours = |h: &Value| Some(h.get("command").and_then(Value::as_str).is_some_and(|c| c.contains(HOOK_MARK)));
    let ev_ok = |ev: &str| -> Option<bool> {
        // d.hooks?.[ev]: an absent or null hooks gives undefined.
        let list = match hooks {
            None | Some(Value::Null) => None,
            Some(h) => prop(h, ev)?,
        };
        some(list, |m| some(prop(m, "hooks")?, ours))
    };
    for ev in HOOK_EVENTS {
        match ev_ok(ev) {
            Some(true) => {}
            _ => return false,
        }
    }
    true
}

/// CodingAgents.view with hooks, as Node's list is right after start: coding-agents.json read and cleaned, nothing
/// running and no Claude Code session from outside Bob.
pub fn agents_view(cfg: &Value, m: &Machine) -> Value {
    let file = crate::people::own_dir_of(cfg).join("coding-agents.json");
    let j = std::fs::read(&file).ok().and_then(|t| {
        let t = String::from_utf8_lossy(&t).into_owned();
        serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()
    });
    // cleanStore({}) when the file is missing, isn't JSON, or is JSON null (cleanStore(null) throws, caught).
    let store = clean_store(&j.filter(|j| !j.is_null()).unwrap_or(json!({})));
    view_of(&store, &[], m)
}

/// CodingAgents.view with hooks for a list held in memory and the Claude Code sessions outside Lightsmith
/// (shell/coding_agents.rs keeps both while agents run).
pub fn view_of(store: &Value, outside: &[Value], m: &Machine) -> Value {
    let agents = store["agents"].as_array().cloned().unwrap_or_default();
    let custom_cmd = store["custom"]["cmd"].as_str().unwrap_or("").to_string();
    let mut found = Map::new();
    for (id, _, _, cmd) in KINDS {
        let f = if id == "custom" { !custom_cmd.is_empty() && find_on_path(m, &custom_cmd).is_some() } else { find_on_path(m, cmd).is_some() };
        found.insert(id.into(), json!(f));
    }
    let kinds: Vec<Value> = KINDS.iter().map(|(id, name, maker, cmd)| json!({ "id": id, "name": name, "maker": maker, "cmd": if *id == "custom" { custom_cmd.as_str() } else { cmd }, "accounts": true })).collect();
    let list: Vec<Value> = agents
        .iter()
        .map(|a| {
            let mut v = a.clone();
            let log = a["log"].as_array().cloned().unwrap_or_default();
            v["log"] = json!(log[log.len().saturating_sub(40)..]);
            let kind = js::string(Some(&a["kind"]));
            v["kindName"] = match kind_of(&kind).flatten() {
                Some(n) if !n.is_empty() => json!(n),
                _ => a["kind"].clone(),
            };
            let then = &a["then"];
            v["thenName"] = agents.iter().find(|x| &x["id"] == then || &x["name"] == then).map(|x| x["name"].clone()).unwrap_or(json!(""));
            let st = a["state"].as_str().unwrap_or("");
            v["stateWords"] = json!(match st {
                "idle" => "ready",
                "needs-you" => "needs you",
                s => s,
            });
            v
        })
        .collect();
    let count = |s: &str| agents.iter().chain(outside.iter()).filter(|a| a["state"] == s).count();
    json!({
        "on": store["on"],
        "total": agents.len(),
        "working": count("working"),
        "needsYou": count("needs-you"),
        // `this.os_ !== 'android'`: platform.js OS is only ever win, mac or linux, so Node always says here.
        "here": true,
        "handOff": store["handOff"],
        "claudeStatus": store["claudeStatus"],
        "custom": store["custom"],
        "kinds": kinds,
        "found": found,
        "agents": list,
        "outside": outside.iter().map(|o| { let mut o = o.clone(); let w = match o["state"].as_str().unwrap_or("") { "idle" => "ready", "needs-you" => "needs you", s => s }.to_string(); o["stateWords"] = json!(w); o }).collect::<Vec<_>>(),
        "hooks": hooks_connected(&claude_settings_file(m)),
    })
}

/// GET /api/coding-agents. Cut-over: Node reads coding-agents.json once at start and keeps the agents, their runs and
/// the Claude Code sessions outside Bob in memory; Rust gives the list as Node has it right after start.
pub fn get_coding_agents(b: &Brain, _c: &Call) -> Reply {
    // Once Lightsmith runs coding agents itself (shell/coding_agents.rs), the list it holds is the one to show.
    if let Some(a) = crate::shell::coding_agents::running(b) {
        return Reply::ok(a.view());
    }
    Reply::ok(agents_view(&b.cfg(), &b.machine))
}

// ---------------------------------------------------------------- the email account (email-account.js)

/// more-tools.js clip: `String(v ?? '')` with control characters as spaces, trimmed, at most n long.
fn clip(v: Option<&Value>, n: usize) -> String {
    let t = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let t: String = t.chars().map(|c| if (c as u32) < 0x20 { ' ' } else { c }).collect();
    js::slice(js::trim(&t), n)
}

/// A host name as cleanMoreTools keeps it: only word characters, dots and dashes.
fn host_of(v: Option<&Value>) -> String {
    clip(v, 120).chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).collect()
}

/// A port as cleanMoreTools keeps it, or `or`.
fn port_of(v: Option<&Value>, or: f64) -> f64 {
    let p = js::round(js::number(v));
    if (1.0..=65535.0).contains(&p) {
        p
    } else {
        or
    }
}

/// email-send.js smtpFor: the sending server for a reading server, from Bob's list of known ones, otherwise the
/// reading server's name with imap. made smtp.
pub fn smtp_for(imap_host: &str) -> (String, f64) {
    const KNOWN: &[(&str, &str, f64)] = &[
        (r"(^|\.)gmail\.com$|googlemail\.com$", "smtp.gmail.com", 465.0),
        (r"outlook|office365|hotmail|live\.com$", "smtp-mail.outlook.com", 587.0),
        (r"(^|\.)me\.com$|icloud\.com$", "smtp.mail.me.com", 587.0),
        (r"yahoo\.", "smtp.mail.yahoo.com", 465.0),
        (r"fastmail\.", "smtp.fastmail.com", 465.0),
        (r"(^|\.)aol\.com$", "smtp.aol.com", 465.0),
        (r"zoho\.", "smtp.zoho.com", 465.0),
        (r"gmx\.", "mail.gmx.com", 465.0),
    ];
    let h = js::trim(&imap_host.to_lowercase()).to_string();
    if h.is_empty() {
        return (String::new(), 465.0);
    }
    for (rx, host, port) in KNOWN {
        if regex::Regex::new(rx).is_ok_and(|r| r.is_match(&h)) {
            return (host.to_string(), *port);
        }
    }
    let re = regex::Regex::new(r"^imap[0-9]*\.").expect("a fixed pattern");
    (re.replace(&h, "smtp.").into_owned(), 465.0)
}

/// The server, port and address mail is sent from with these settings.
pub(crate) fn sending(cfg: &Value) -> (String, u16, String) {
    let mt = get(cfg, "moreTools").filter(|v| v.is_object()).cloned().unwrap_or(json!({}));
    let (host, port) = smtp_for(&host_of(mt.get("emailHost")));
    let own = host_of(mt.get("emailSendHost"));
    let host = if own.is_empty() { host } else { own };
    (host, port_of(mt.get("emailSendPort"), port) as u16, clip(mt.get("emailUser"), 160))
}

/// GET /api/email-account: email-account.js accountView, for whoever is in (people.rs lays their account over
/// moreTools.email*, and forUser names them). The app password is never shown, only whether one is saved: secret-box.js keyValue, the environment Bob
/// started with, then the locked box.
pub fn get_email_account(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let mt = get(&cfg, "moreTools").filter(|v| v.is_object()).cloned().unwrap_or(json!({}));
    let host = host_of(mt.get("emailHost"));
    let user = clip(mt.get("emailUser"), 160);
    let folder = clip(mt.get("emailFolder"), 80).replace(['"', '\\'], "");
    let send_host = host_of(mt.get("emailSendHost"));
    let send_port = port_of(mt.get("emailSendPort"), 0.0);
    let (auto_host, auto_port) = smtp_for(&host);
    let send_host_out = if send_host.is_empty() { auto_host } else { send_host.clone() };
    let send_port_out = if send_port == 0.0 { auto_port } else { send_port };
    let password = crate::lab_hf::key_value(b, &cfg, "BOB_EMAIL_PASSWORD");
    let can_send = !user.is_empty() && !send_host_out.is_empty() && !password.is_empty();
    Reply::ok(json!({
        "host": host,
        "port": js::num(port_of(mt.get("emailPort"), 993.0)),
        "user": user,
        "folder": if folder.is_empty() { "INBOX".to_string() } else { folder },
        "sendHost": send_host_out,
        "sendPort": js::num(send_port_out),
        "sendAuto": send_host.is_empty(),
        "passwordSaved": !password.is_empty(),
        "readOn": get(&cfg, "moreTools").and_then(|m| m.get("email")) == Some(&Value::Bool(true)),
        "canSend": can_send,
        "forUser": if js::truthy(get(&cfg, "profileNow")) { crate::people::view(&cfg)["currentName"].clone() } else { json!("") }
    }))
}

/// POST /api/email-account { host, port, user, folder, sendHost, sendPort, password, forgetPassword, testRead,
/// testSend } (email-account.js): the owner's account. The password goes only into the locked store. testSend sends one
/// email from the account to itself.
pub fn post_email_account(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Your email account can only be changed on this computer itself.");
    }
    let r = save_email_account(b, &c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({})), &crate::agent::mail_read::real_connect(), &crate::email_send::Real);
    let view = |head: Value, code: u16| {
        let mut o = get_email_account(b, c).body;
        for (k, v) in head.as_object().into_iter().flatten() {
            o[k.as_str()] = v.clone();
        }
        Reply::json(code, o)
    };
    match r {
        Ok(Some(said)) => view(json!({ "test": said }), 200),
        Ok(None) => view(json!({}), 200),
        Err(e) => view(json!({ "error": e }), 400),
    }
}

fn save_email_account(b: &Brain, bd: &Value, read: &crate::agent::mail_read::Connect, send: &dyn crate::email_send::Ways) -> Result<Option<String>, String> {
    use crate::more_tools::{clean_more_tools, more_tools, EMAIL_KEY};
    let log = |t: &str| crate::logbook::log(&b.cfg(), "settings", &format!("Email account: {t}"));
    let cfg = b.cfg();
    // The account of whoever is in: the owner's is in the settings, anyone else's in their own folder (people.rs).
    let person = js::truthy(cfg.get("profileNow"));
    if person {
        let p = bd["password"].as_str().map(js::trim).filter(|p| !p.is_empty());
        let forget = bd["forgetPassword"] == true;
        if p.is_some() || forget || ["host", "port", "user", "folder", "sendHost", "sendPort"].iter().any(|k| bd.get(*k).is_some()) {
            crate::people::save_account(b, &cfg, bd, p, forget)?;
            log("saved for the person who is signed in");
        }
    }
    let mut all = more_tools(&cfg);
    let mut any = false;
    for (k, f) in [("host", "emailHost"), ("port", "emailPort"), ("user", "emailUser"), ("folder", "emailFolder"), ("sendHost", "emailSendHost"), ("sendPort", "emailSendPort")] {
        if let Some(v) = bd.get(k).filter(|_| !person) {
            all[f] = v.clone();
            any = true;
        }
    }
    if any {
        crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "moreTools": clean_more_tools(Some(&all)) })).map_err(|e| format!("Couldn't save that ({e})."))?;
        log("details saved");
    }
    if let Some(p) = bd["password"].as_str().map(js::trim).filter(|p| !p.is_empty() && !person) {
        b.save_key(EMAIL_KEY, p)?;
        log("app password saved (locked)");
    }
    if bd["forgetPassword"] == true && !person {
        b.save_key(EMAIL_KEY, "")?;
        log("app password removed");
    }
    let keys = crate::agent::web::brain_keys(b);
    if bd["testSend"] == true {
        let a = get_email_account(b, &Call::get("/api/email-account")).body;
        let t = |k: &str| js::string_or_empty(a.get(k));
        let (host, user) = (t("sendHost"), t("user"));
        let r = crate::email_send::to_self(send, &host, a["sendPort"].as_u64().unwrap_or(465) as u16, &user, &keys(EMAIL_KEY), "Lightsmith: test email", "This is a test from Settings, Email account. Sending works.", js::now_ms() as i64);
        return Ok(Some(match r {
            Ok(()) => {
                log("test email sent to the account itself");
                format!("Sent a test email to {}.", crate::email_send::mask(&user))
            }
            Err(e) => format!("Sending didn't work: {e}."),
        }));
    }
    if bd["testRead"] == true {
        let mail = crate::agent::mail_read::Mail { cfg: b.cfg(), password: std::sync::Arc::new(move || keys(EMAIL_KEY)), connect: read.clone(), now: js::now_ms() as i64, data_dir: crate::people::own_dir(&b.home.data_dir) };
        return Ok(Some(match crate::agent::mail_read::list_mail(&mail, 1.0, "", "", 1.0, false) {
            Ok((n, _)) => format!("Reading works. {n} message{} today.", if n == 1 { "" } else { "s" }),
            Err(e) => format!("Reading didn't work: {e}"),
        }));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::telegram::TOKEN_ENV;

    #[test]
    fn keys_come_from_the_environment_the_env_file_or_the_locked_box() {
        let dir = std::env::temp_dir().join(format!("ls-rooms-{}", std::process::id()));
        let data = dir.join("data");
        std::fs::create_dir_all(dir.join(".config").join("bob")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let cfg = json!({ "dataDir": data.to_string_lossy() });
        let bx = LockedBox::with_key([7; 32], "file");
        let mut m = Machine::test();
        m.platform = "linux".into();
        m.home_dir = dir.clone();
        assert_eq!(rent_key(&cfg, &m, &bx, TOKEN_ENV), "");
        std::fs::write(dir.join(".config").join("bob").join("env"), "# mine\r\nexport BOB_TELEGRAM_TOKEN = \"from-file\"\r\nlower=x\r\n").unwrap();
        assert_eq!(rent_key(&cfg, &m, &bx, TOKEN_ENV), "from-file");
        // Sealed with Node 22's secret-box.js under the made-up key [7; 32].
        std::fs::write(data.join("keys.json"), r#"{"BOB_TELEGRAM_TOKEN":"bobsecret1:AAECAwQFBgcICQoL/LqDArcm03o0gDjxjzJ4KXXgjRUwfKlpA92O+Yw="}"#).unwrap();
        assert_eq!(rent_key(&cfg, &m, &bx, TOKEN_ENV), "made-up token");
        assert_eq!(rent_key(&cfg, &m, &LockedBox::closed("file", true), TOKEN_ENV), "from-file", "a box that can't open it reads as no key");
        m.env.insert(TOKEN_ENV.into(), "from-env".into());
        assert_eq!(rent_key(&cfg, &m, &bx, TOKEN_ENV), "from-env");
        m.env.insert("BOB_RENT_KEYS".into(), "off".into());
        assert_eq!(rent_key(&cfg, &m, &bx, TOKEN_ENV), "");
        m.env.remove("BOB_RENT_KEYS");
        m.env.insert("BOB_KEYS".into(), "store".into());
        assert_eq!(rent_key(&cfg, &m, &bx, TOKEN_ENV), "made-up token");
        m.platform = "win32".into();
        m.env.clear();
        std::fs::remove_file(data.join("keys.json")).unwrap();
        assert_eq!(rent_key(&cfg, &m, &bx, TOKEN_ENV), ""); // Windows has no env file
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sending_server_is_worked_out_as_email_send_js_does() {
        assert_eq!(smtp_for("imap.gmail.com"), ("smtp.gmail.com".into(), 465.0));
        assert_eq!(smtp_for("outlook.office365.com"), ("smtp-mail.outlook.com".into(), 587.0));
        assert_eq!(smtp_for(" IMAP2.Example.org "), ("smtp.example.org".into(), 465.0));
        assert_eq!(smtp_for("mail.example.org"), ("mail.example.org".into(), 465.0));
        assert_eq!(smtp_for(""), (String::new(), 465.0));
        assert_eq!(clip(Some(&json!(" a\tb ")), 10), "a b");
        assert_eq!(host_of(Some(&json!("imap.ex ample.org/x"))), "imap.example.orgx");
        assert_eq!(port_of(Some(&json!("993.4")), 0.0), 993.0);
        assert_eq!(port_of(Some(&json!(70000)), 993.0), 993.0);
    }

    #[test]
    fn programs_are_found_on_the_path() {
        // A folder relative to the test's own (the crate's): a full Windows folder has a drive's colon, which a Linux
        // PATH would split.
        let dir = PathBuf::from(format!("ls-rooms-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("codex.cmd"), "x").unwrap();
        std::fs::write(dir.join("claude"), "x").unwrap();
        let mut m = Machine::test();
        m.env.insert("PATH".into(), format!("\"{}\"", dir.to_string_lossy()));
        m.env.insert("BOB_PLATFORM".into(), "win".into());
        m.env.insert("PATHEXT".into(), ".EXE;.CMD".into());
        assert_eq!(find_on_path(&m, "codex"), Some(dir.join("codex.cmd")));
        assert_eq!(find_on_path(&m, "claude"), None); // Windows can't start a name with no ending
        m.env.insert("BOB_PLATFORM".into(), "linux".into());
        assert_eq!(find_on_path(&m, "claude"), Some(dir.join("claude")));
        assert_eq!(find_on_path(&m, " "), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hooks_count_only_when_every_event_has_bobs() {
        let dir = std::env::temp_dir().join(format!("ls-rooms-hooks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.json");
        let ours = json!([{ "hooks": [{ "command": "curl http://127.0.0.1:7777/api/coding-agents/hook" }] }]);
        let all = json!({ "hooks": { "UserPromptSubmit": ours, "Notification": ours, "Stop": ours, "SessionEnd": ours } });
        std::fs::write(&f, format!("\u{feff}{all}")).unwrap();
        assert!(hooks_connected(&f));
        let mut three = all.clone();
        three["hooks"]["Stop"] = json!([{ "hooks": [{ "command": "other" }] }]);
        std::fs::write(&f, three.to_string()).unwrap();
        assert!(!hooks_connected(&f));
        let mut odd = all.clone();
        odd["hooks"]["Stop"] = json!("text");
        std::fs::write(&f, odd.to_string()).unwrap();
        assert!(!hooks_connected(&f));
        std::fs::write(&f, "null").unwrap();
        assert!(!hooks_connected(&f));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agents_are_cleaned_as_node_loads_them() {
        let s = clean_store(&json!({ "on": true, "custom": [], "agents": [
            { "id": "0123456789ab", "kind": "claude", "name": "  My Helper!! ", "state": "working", "log": [1, null, "x"], "at": "5" },
            { "id": "0123456789ac", "kind": "codex", "name": "my-helper", "then": "0123456789ab", "account": "--Work Acct--" },
            { "kind": "nope", "name": "x" },
            { "kind": "claude", "name": "123" },
            null
        ] }));
        let a = &s["agents"];
        assert_eq!(a.as_array().unwrap().len(), 2);
        assert_eq!(a[0]["name"], "my-helper");
        assert_eq!(a[0]["state"], "stopped");
        assert_eq!(a[0]["log"], json!(["1", "null", "x"]));
        assert_eq!(a[0]["at"], 5);
        assert_eq!(a[1]["name"], "my-helper-1");
        assert_eq!(a[1]["account"], "work-acct");
        assert_eq!(s["custom"], json!({ "cmd": "", "args": [] }));
    }

    #[test]
    fn the_email_accounts_details_are_saved_cleaned_and_only_from_here() {
        let dir = std::env::temp_dir().join(format!("ls-email-account-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"lockSecrets":false}"#).unwrap();
        let b = Brain::with_machine(crate::Home::new(dir.join("config.json"), Some(dir.clone()), &Value::Null), Machine::test());
        let post = |v: Value| post_email_account(&b, &Call::post("/api/email-account", v));
        assert_eq!(post_email_account(&b, &Call { local: false, ..Call::post("/api/email-account", json!({})) }).status, 403);
        let r = post(json!({ "host": "imap.example.com", "user": "me@example.com", "port": "993", "password": " made-up " }));
        assert_eq!((r.status, &r.body["sendHost"], &r.body["passwordSaved"], &r.body["canSend"]), (200, &json!("smtp.example.com"), &json!(true), &json!(true)));
        assert!(!r.body.to_string().contains("made-up") && !b.cfg().to_string().contains("made-up"));
        let r = post(json!({ "forgetPassword": true, "folder": "Work" }));
        assert_eq!((&r.body["passwordSaved"], &r.body["host"], &r.body["folder"]), (&json!(false), &json!("imap.example.com"), &json!("Work")), "the rest stays");
        assert_eq!(post(json!({ "testSend": true })).body["test"], "Sending didn't work: no app password is saved for this account.");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
