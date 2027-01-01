// Bob's Hands as Settings shows them: GET /api/hands (hands.js handsView) and the parts it is made of: the Hands this
// computer has, the folders offered and allowed, recipes, the file-job journal and the run log (hands.js,
// hands-files.js), the helpers found (office.js officeView), the tools Bob made (selftools.js), the connected apps
// (mcp.js, with hands-run.js checkCommand for the ones Bob would start), tool packs (toolpacks.js), Bob's own browser
// window (hands-browser.js) and the Sort and rename examples (sort-names.js). The fixed lists come from Bob's source
// through brain/tools/rest-tables.mjs.
//
// It is a cut-over group: what is running, whether the sandbox for made tools was checked, which connected apps are
// started are Node's memory; Rust gives the answer of a Bob that has started nothing. Whether a browser is there for the Browser Hand is looked up on the computer (agent/browser_hand.rs find_browser).

use crate::config::{self, Machine};
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn tables() -> &'static Value {
    &crate::voice::tables()["hands"]
}

/// What the Hands answers need: the settings, the computer, and Bob's config file (always off-limits).
pub struct Cx<'a> {
    pub cfg: &'a Value,
    pub m: &'a Machine,
    pub config_file: PathBuf,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

// ---------------------------------------------------------------- settings (hands-settings.js)

/// handsSettings: the Hands settings, cleaned.
pub fn settings(cfg: &Value) -> Value {
    config::clean_hands(js::or(get(cfg, "hands"), &json!({})))
}

/// limitOn: a hard limit is on unless switched off.
pub fn limit_on(cfg: &Value, k: &str) -> bool {
    settings(cfg)["limits"].get(k) != Some(&Value::Bool(false))
}

/// handOn: the master switch, this Hand's switch, and the chat page's Hands switch not stopped, on a computer that has it.
pub fn hand_on(cfg: &Value, id: &str, os: &str) -> bool {
    let here = tables()["hands"].as_array().unwrap().iter().find(|h| h["id"] == id).is_some_and(|h| h["platforms"].as_array().is_none_or(|p| p.iter().any(|x| x == os)));
    let h = settings(cfg);
    here && h["enabled"] == true && h["held"] != true && h[id]["on"] == true
}

/// The Hand a tool belongs to (HANDS[id].tools in hands-settings.js; Undo belongs to Files, the first that lists it).
pub fn hand_of_tool(name: &str) -> Option<&'static str> {
    const TOOLS: &[(&str, &[&str])] = &[
        ("files", &["file_hands", "undo_files"]),
        ("sort", &["sort_files"]),
        ("run", &["run_command", "run_recipe"]),
        ("schedules", &["schedule_job", "list_schedules", "change_schedule"]),
        ("apps", &["open_app", "app_look", "app_act"]),
        ("office", &["convert_file", "office_read", "office_make", "office_edit"]),
        ("security", &["security_check", "defender_scan", "inspect_file", "strip_metadata", "osint_lookup", "check_exposure", "security_tips"]),
        ("maker", &["make_tool", "use_my_tool", "my_tools"]),
        ("browser", &["browser_open", "browser_read", "browser_act"]),
        ("mcp", &["mcp_tools", "mcp_use"]),
        ("routines", &["routines"]),
        ("packs", &["pack_tools", "use_pack_tool", "pack_job"]),
    ];
    TOOLS.iter().find(|(_, t)| t.contains(&name)).map(|(id, _)| *id)
}

/// handOffWhy: why a Hand's tool can't run now, in Bob's words.
pub fn hand_off_why(cfg: &Value, id: &str, os: &str) -> String {
    let who = cfg.get("userName").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "The user".into());
    let hand = tables()["hands"].as_array().unwrap().iter().find(|h| h["id"] == id).cloned().unwrap_or(Value::Null);
    let label = s(&hand, "label");
    if let Some(p) = hand["platforms"].as_array().filter(|p| !p.iter().any(|x| x == os)) {
        let names: Vec<&str> = p.iter().map(|o| match o.as_str() {
            Some("win") => "Windows",
            Some("mac") => "a Mac",
            Some("linux") => "Linux",
            _ => "undefined",
        }).collect();
        return format!("The \"{label}\" Hand only works on {}, so it isn't on this replicant matrix.", names.join(" and "));
    }
    let h = settings(cfg);
    let own = h[id]["on"] == true;
    if h["enabled"] == true && h["held"] == true && own {
        return format!("Hands are stopped with the Hands switch on the chat page. {who} can switch them back on there.");
    }
    if h["enabled"] != true && own {
        return format!("Hands are off in Settings (the \"Let Bob use Hands\" switch). {who} can turn it on in Settings, Hands.");
    }
    if h["enabled"] != true {
        return format!("Hands are off in Settings. {who} can turn on \"Let Bob use Hands\" and \"{label}\" in Settings, Hands.");
    }
    format!("The \"{label}\" Hand is off. {who} can turn it on in Settings, Hands.")
}

/// handsHere: the Hands this computer has, with their words for it.
pub fn hands_here(os: &str) -> Value {
    let list: Vec<Value> = tables()["hands"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["platforms"].as_array().is_none_or(|p| p.iter().any(|x| x == os)))
        .map(|h| {
            let what = h["whatOn"].get(os).cloned().unwrap_or_else(|| h["what"].clone());
            let mut o = json!({ "id": h["id"], "label": h["label"], "what": what });
            if h["trial"].as_array().is_some_and(|t| t.iter().any(|x| x == os)) {
                o["trial"] = json!(true);
            }
            o
        })
        .collect();
    Value::Array(list)
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    js::concat_list(v).iter().map(|x| js::string(Some(x))).collect()
}

fn unique(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in list {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// readOnlyRoots: Bob's own folders always, the read-only projects unless that limit is off.
pub fn read_only_roots(cfg: &Value) -> Vec<String> {
    if !truthy(get(cfg, "ownReadOnlyRoots")) || limit_on(cfg, "readOnly") {
        let mut all = str_list(get(cfg, "readOnlyRoots"));
        all.extend(str_list(settings(cfg).get("readOnlyFolders")));
        return unique(all);
    }
    str_list(get(cfg, "ownReadOnlyRoots"))
}

/// A real path as config.js norm makes it (links resolved where the path exists; lower case on Windows).
fn norm(m: &Machine, p: &Path) -> String {
    fn real(p: &Path) -> PathBuf {
        if let Ok(r) = std::fs::canonicalize(p) {
        #[cfg(windows)]
        let r = crate::js::real(&r);
            return r;
        }
        match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) if parent != p => real(parent).join(name),
            _ => p.to_path_buf(),
        }
    }
    let r = js::ps(&real(&js::resolve(p)));
    if m.os() == "win" {
        r.to_lowercase()
    } else {
        r
    }
}

/// config.js isInside.
pub fn is_inside(m: &Machine, root: &str, target: &str) -> bool {
    let (r, t) = (norm(m, Path::new(root)), norm(m, Path::new(target)));
    let sep = std::path::MAIN_SEPARATOR;
    t == r || t.starts_with(&if r.ends_with(sep) { r.clone() } else { format!("{r}{sep}") })
}
pub fn inside_any(m: &Machine, roots: &[String], target: &str) -> bool {
    roots.iter().any(|r| is_inside(m, r, target))
}

/// hands-files.js handsRoots: the ticked folders, minus anything read-only or Bob's own.
pub fn hands_roots(cx: &Cx) -> Vec<String> {
    let mut ro = read_only_roots(cx.cfg);
    ro.push(js::ps(&cx.m.app_dir));
    ro.push(s(cx.cfg, "dataDir"));
    ro.retain(|r| !r.is_empty());
    str_list(settings(cx.cfg).get("folders")).into_iter().filter(|f| !inside_any(cx.m, &ro, f)).collect()
}

/// hands.js folderCandidates: the usual folders in the home folder, then the readable folders, those that are
/// folders and not read-only or Bob's own. The home folder's are the computer's own (asked through the `Machine`).
pub fn folder_candidates(cx: &Cx) -> Vec<String> {
    let mut ro = read_only_roots(cx.cfg);
    ro.extend([js::ps(&cx.m.app_dir), s(cx.cfg, "dataDir"), s(cx.cfg, "innDir")]);
    ro.retain(|r| !r.is_empty());
    let home: Vec<String> = ["Downloads", "Desktop", "Documents", "Pictures", "Videos", "Music"].iter().map(|d| js::ps(&cx.m.home_dir.join(d))).collect();
    let mut list = home.clone();
    list.extend(str_list(get(cx.cfg, "readRoots")));
    unique(list)
        .into_iter()
        .filter(|d| {
            let dir = if home.contains(d) { (cx.m.outside_exists)(Path::new(d)) } else { js::is_dir(Path::new(d)) };
            dir && !inside_any(cx.m, &ro, d)
        })
        .collect()
}

// ---------------------------------------------------------------- files Bob keeps (hands.js, hands-files.js)

fn data(cfg: &Value, f: &str) -> PathBuf {
    Path::new(&s(cfg, "dataDir")).join(f)
}

fn read_list(p: &Path) -> Vec<Value> {
    js::read_json_strict(p).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// loadRecipes: the saved commands with a name and a command.
pub fn recipes(cfg: &Value) -> Vec<Value> {
    read_list(&data(cfg, "hands-recipes.json")).into_iter().filter(|x| truthy(Some(x)) && truthy(get(x, "name")) && truthy(get(x, "cmd"))).collect()
}

/// `x.length` of a list or a text (undefined otherwise, which JSON leaves out).
fn length(v: Option<&Value>) -> Option<Value> {
    match v {
        Some(Value::Array(a)) => Some(json!(a.len())),
        Some(Value::String(t)) => Some(json!(js::len16(t))),
        _ => None,
    }
}

/// The newest 15 file jobs, newest first. Err is the TypeError Node answers 500 with: an entry that is null, or one
/// without steps (`j.steps.length`).
pub fn journal(cfg: &Value) -> Result<Vec<Value>, String> {
    let all = read_list(&data(cfg, "hands-journal.json"));
    let mut out = vec![];
    for j in all.iter().rev().take(15) {
        if j.is_null() {
            return Err("Cannot read properties of null (reading 'id')".into());
        }
        match j.get("steps") {
            None => return Err("Cannot read properties of undefined (reading 'length')".into()),
            Some(Value::Null) => return Err("Cannot read properties of null (reading 'length')".into()),
            _ => {}
        }
        let mut o = Map::new();
        for k in ["id", "at", "label"] {
            if let Some(v) = j.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
        if let Some(n) = length(j.get("steps")) {
            o.insert("steps".into(), n);
        }
        o.insert("undone".into(), json!(truthy(j.get("undone"))));
        out.push(Value::Object(o));
    }
    Ok(out)
}

/// The newest 15 runs, newest first.
pub fn runs(cfg: &Value) -> Vec<Value> {
    read_list(&data(cfg, "hands-runs.json")).into_iter().rev().take(15).collect()
}

// ---------------------------------------------------------------- helpers found (office.js officeView)

pub fn office_view(cfg: &Value, m: &Machine) -> Value {
    let o = crate::setup::find_office(cfg, m);
    let f = crate::setup::find_ffmpeg(cfg, m);
    let pictures = if matches!(m.platform.as_str(), "win32" | "darwin") {
        json!("built in")
    } else if f.is_some() {
        json!("FFmpeg")
    } else {
        Value::Null
    };
    json!({
        "office": o.map(|o| json!({ "name": o.name, "version": o.version, "where": o.where_, "dir": o.dir })),
        "ffmpeg": f.map(|f| json!({ "where": f.where_, "exe": f.exe })),
        "pictures": pictures,
    })
}

// ---------------------------------------------------------------- tools Bob made, tool packs (selftools.js, toolpacks.js)

/// selftools.js hashFiles: every file under a folder (not its top-level work folder) with its SHA-256.
pub fn hash_files(dir: &Path) -> Map<String, Value> {
    fn walk(d: &Path, rel: &str, out: &mut Map<String, Value>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if rel.is_empty() && name == "work" {
                continue;
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                walk(&e.path(), &r, out);
            } else if t.is_file() {
                if let Ok(b) = std::fs::read(e.path()) {
                    out.insert(r, json!(crate::hash::sha256_hex(&b)));
                }
            }
        }
    }
    let mut out = Map::new();
    walk(dir, "", &mut out);
    out
}

/// sameHashes: the same files with the same hashes.
pub fn same_hashes(a: &Map<String, Value>, b: Option<&Value>) -> bool {
    let empty = Map::new();
    let b = b.and_then(Value::as_object).unwrap_or(&empty);
    a.len() == b.len() && a.iter().all(|(k, v)| b.get(k) == Some(v))
}

fn or_val(v: Option<&Value>, d: Value) -> Value {
    if truthy(v) {
        v.unwrap().clone()
    } else {
        d
    }
}

/// The live tools Bob made, as Settings shows them.
pub fn self_tools(cfg: &Value) -> Vec<Value> {
    list_tools(cfg, false)
}

/// A tool waits this long on the Recently deleted shelf (selftools.js KEEP_DELETED_MS).
pub const KEEP_DELETED_MS: f64 = 30.0 * 24.0 * 60.0 * 60_000.0;

/// selftools.js listTools, live ones or the shelf (`deleted`), with the folder as `folder`. Node clears tools past
/// their 30 days on the shelf first (sweepDeleted); they are left out here without being touched.
pub fn list_tools(cfg: &Value, deleted: bool) -> Vec<Value> {
    let now = js::now_ms();
    let approved = js::read_json_strict(&data(cfg, "selftools.json")).filter(Value::is_object).unwrap_or(json!({}));
    let all = approved.as_object().unwrap();
    // A record that is null makes Node's list fail, and Settings shows none.
    if all.values().any(Value::is_null) {
        return vec![];
    }
    let tools_dir = Path::new(&s(cfg, "innDir")).join("tools");
    let mut list: Vec<Value> = all
        .iter()
        .filter(|(_, a)| truthy(a.get("deleted")) == deleted && !(truthy(a.get("deleted")) && now - js::number(a.get("deleted")) > KEEP_DELETED_MS))
        .map(|(name, a)| {
            let dir = tools_dir.join(name);
            let spec = js::read_json_strict(&dir.join("tool.json")).filter(|v| !v.is_null());
            let sp = |k: &str| spec.as_ref().and_then(|x| x.get(k));
            let mut state = if a.get("on") == Some(&Value::Bool(false)) { "off" } else { "on" };
            if spec.is_none() || !js::exists(&dir.join("tool.mjs")) {
                state = "missing";
            } else if !same_hashes(&hash_files(&dir), a.get("hashes")) {
                state = "changed";
            }
            // The sizes add up until the first file that can't be read (one try around the loop).
            let mut bytes = 0u64;
            for f in js::spread(a.get("hashes")).keys() {
                match std::fs::metadata(dir.join(f)) {
                    Ok(md) => bytes += md.len(),
                    Err(_) => break,
                }
            }
            let mut o = Map::new();
            o.insert("name".into(), json!(name));
            o.insert("what".into(), if truthy(sp("what")) { sp("what").unwrap().clone() } else { or_val(a.get("what"), json!("")) });
            o.insert("when".into(), or_val(sp("when"), json!("")));
            o.insert("example".into(), or_val(sp("test"), Value::Null));
            o.insert("inputs".into(), or_val(sp("inputs"), json!({})));
            o.insert("reads".into(), or_val(a.get("reads"), json!([])));
            o.insert("writes".into(), or_val(a.get("writes"), json!([])));
            o.insert("internet".into(), json!(truthy(a.get("internet"))));
            if let Some(n) = length(Some(&or_val(a.get("downloads"), json!([])))) {
                o.insert("downloads".into(), n);
            }
            if let Some(at) = a.get("at") {
                o.insert("at".into(), at.clone());
            }
            o.insert("lastUsed".into(), or_val(a.get("lastUsed"), json!(0)));
            o.insert("bytes".into(), json!(bytes));
            o.insert("state".into(), json!(state));
            if truthy(a.get("deleted")) {
                o.insert("deleted".into(), a["deleted"].clone());
                o.insert("goneAt".into(), js::num(js::number(a.get("deleted")) + KEEP_DELETED_MS));
            }
            o.insert("folder".into(), json!(js::ps(&dir)));
            Value::Object(o)
        })
        .collect();
    list.sort_by(|x, y| crate::settings::locale_cmp(x["name"].as_str().unwrap_or(""), y["name"].as_str().unwrap_or("")));
    list
}

/// toolpacks.js listPacks as Settings shows them.
pub fn packs(cfg: &Value) -> Vec<Value> {
    if !truthy(get(cfg, "dataDir")) {
        return vec![];
    }
    let approved = js::read_json(&data(cfg, "tool-packs.json")).filter(Value::is_object).unwrap_or(json!({}));
    let dir_of = |id: &str| Path::new(&s(cfg, "innDir")).join("tool-packs").join(id);
    let mut list: Vec<Value> = approved
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, a)| {
            let dir = dir_of(id);
            let mut state = if a.get("on") == Some(&Value::Bool(true)) { "on" } else { "off" };
            if !js::exists(&dir.join("bob-pack.json")) {
                state = "missing";
            } else if !same_hashes(&hash_files(&dir), a.get("hashes")) {
                state = "changed";
            }
            json!({
                "id": id, "name": or_val(a.get("name"), json!(id)), "what": or_val(a.get("what"), json!("")), "by": or_val(a.get("by"), json!("")),
                "version": or_val(a.get("version"), json!("")), "link": or_val(a.get("link"), json!("")), "tools": or_val(a.get("tools"), json!([])),
                "jobs": or_val(a.get("jobs"), json!([])), "at": or_val(a.get("at"), json!(0)), "lastUsed": or_val(a.get("lastUsed"), json!(0)),
                "bytes": or_val(a.get("bytes"), json!(0)), "state": state,
            })
        })
        .collect();
    list.sort_by(|x, y| crate::settings::locale_cmp(&js::string(x.get("name")), &js::string(y.get("name"))));
    list
}

// ---------------------------------------------------------------- commands (hands-run.js checkCommand)

const INTERPRETERS: [&str; 12] = ["cmd", "powershell", "pwsh", "python", "python3", "py", "node", "bash", "sh", "wscript", "cscript", "mshta"];
const NO_SCRIPT_HOSTS: [&str; 3] = ["wscript", "cscript", "mshta"];
const SCRIPT_EXT: [&str; 8] = [".ps1", ".bat", ".cmd", ".py", ".js", ".mjs", ".cjs", ".sh"];

fn ext_of(p: &str) -> String {
    let base = p.rsplit(['/', '\\']).next().unwrap_or("");
    match base.rfind('.') {
        Some(i) if i > 0 => base[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// progName: the program's file name, lower case, without .exe, .com, .bat or .cmd.
fn prog_name(m: &Machine, cmd: &str) -> String {
    let base = if m.os() == "win" { cmd.rsplit(['/', '\\']).next() } else { cmd.rsplit('/').next() }.unwrap_or("").to_lowercase();
    for e in [".exe", ".com", ".bat", ".cmd"] {
        if let Some(b) = base.strip_suffix(e) {
            return b.to_string();
        }
    }
    base
}

fn first_match(list: &Value, text: &str) -> Option<String> {
    list.as_array()?.iter().find(|p| crate::agent::jsre::test(p[0].as_str().unwrap(), p[1].as_str().unwrap(), text)).map(|p| p[2].as_str().unwrap().to_string())
}

/// textProblem: what is wrong with this text by the hard limits that are on, or ''.
pub fn text_problem(cfg: &Value, text: &str) -> String {
    if limit_on(cfg, "commands") {
        if let Some(why) = first_match(&tables()["neverText"], text) {
            return why;
        }
    }
    if limit_on(cfg, "sendOut") {
        if let Some(why) = first_match(&tables()["sendText"], text) {
            return format!("{why}, and \"Don't send anything out\" is on");
        }
    }
    String::new()
}

/// tools.js isSensitive: Bob's config, his locked store and link keys always; files with keys or passwords while the
/// secrets limit is on.
pub fn is_sensitive(cx: &Cx, file: &str) -> bool {
    let data_dir = s(cx.cfg, "dataDir");
    let mut own = vec![js::ps(&cx.m.app_dir.join("config.json")), js::ps(&cx.config_file)];
    if !data_dir.is_empty() {
        own.push(js::ps(&Path::new(&data_dir).join("bob-net-link-keys.json")));
    }
    if own.iter().any(|f| is_inside(cx.m, f, file)) {
        return true;
    }
    let p = Path::new(file);
    let base = p.file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
    let low = base.to_lowercase();
    if !data_dir.is_empty() && p.parent().map(js::resolve) == Some(js::resolve(Path::new(&data_dir))) && (low == "keys.json" || low == "mcp-servers.json" || low == "secret-box.json" || (low.starts_with("secret-box.") && low.ends_with(".json"))) {
        return true;
    }
    if !limit_on(cx.cfg, "secrets") {
        return false;
    }
    let names = ["local.properties", "keystore.properties", "google-services.json", "credentials.json", ".npmrc", ".git-credentials"];
    let secret_name = names.contains(&low.as_str()) || low == ".env" || low.starts_with(".env.") || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].iter().any(|k| low.starts_with(k));
    let ext = ext_of(&base);
    if secret_name || [".jks", ".keystore", ".p12", ".pfx", ".pem", ".key", ".db", ".sqlite", ".sqlite3", ".kdbx"].contains(&ext.as_str()) {
        return true;
    }
    let agent = s(cx.cfg, "agentDir");
    !agent.is_empty() && is_inside(cx.m, &js::ps(&Path::new(&agent).join("open-webui-data")), file)
}

/// quoteForShow.
pub fn quote_for_show(a: &str) -> String {
    if a.is_empty() {
        "\"\"".into()
    } else if a.chars().any(|c| js::is_js_space(c) || "\"'&|<>^%!;".contains(c)) {
        format!("\"{}\"", a.replace('"', "\\\""))
    } else {
        a.to_string()
    }
}

/// pathsIn: the parts of an argument that look like paths, resolved against the working folder.
fn paths_in(m: &Machine, a: &str, cwd: &str) -> Vec<String> {
    let mut s = a.to_string();
    if s.starts_with(['"', '\'']) {
        s.remove(0);
    }
    if s.ends_with(['"', '\'']) {
        s.pop();
    }
    let after_eq = s.split('=').skip(1).collect::<Vec<_>>().join("=");
    let after_flag = crate::agent::jsre::replace(r"^-+[\w-]+[:=]", "", &s, "");
    let mut out = vec![];
    for piece in [s.clone(), after_eq, after_flag] {
        if piece.is_empty() {
            continue;
        }
        let drive = crate::agent::jsre::test(r"^[a-zA-Z]:[\\/]", "", &piece);
        if js::is_abs(&piece) || drive {
            out.push(js::ps(&js::resolve(Path::new(&piece))));
        } else if crate::agent::jsre::test(r"[\\/]|\.\w{1,6}$", "", &piece) {
            out.push(js::ps(&js::resolve(&Path::new(cwd).join(&piece))));
        }
    }
    let _ = m;
    out
}

/// What checkCommand says of an allowed command.
#[derive(Debug, Clone, PartialEq)]
pub struct CmdOk {
    pub line: String,
    pub kind: &'static str,
    pub file: String,
}

/// hands-run.js checkCommand: is this command allowed at all? Err holds the reason in Bob's words. `cwd` must be a
/// folder that exists; the home folder is the computer's own (asked through the `Machine`).
pub fn check_command(cx: &Cx, cmd: &Value, args: &Value, cwd: &str) -> Result<CmdOk, String> {
    let Some(cmd) = cmd.as_str().filter(|c| !js::trim(c).is_empty()) else { return Err("No program was given.".into()) };
    if js::len16(cmd) > 400 || cmd.contains('\0') {
        return Err("That program name is not valid.".into());
    }
    let args: Vec<String> = match args.as_array() {
        Some(a) if a.len() <= 100 && a.iter().all(|x| x.as_str().is_some_and(|t| js::len16(t) <= 4000 && !t.contains('\0'))) => a.iter().map(|x| x.as_str().unwrap().to_string()).collect(),
        _ => return Err("The arguments must be a short list of plain text.".into()),
    };
    if cwd.is_empty() || !crate::js::is_abs(cwd) {
        return Err("A full working folder is needed, like C:\\Users\\you\\Projects\\app.".into());
    }
    let is_dir = if Path::new(cwd) == cx.m.home_dir { (cx.m.outside_exists)(Path::new(cwd)) } else { js::is_dir(Path::new(cwd)) };
    if !is_dir {
        return Err(format!("The folder {cwd} doesn't exist."));
    }
    if inside_any(cx.m, &read_only_roots(cx.cfg), cwd) {
        return Err(format!("{cwd} is read-only for Bob (his own files, backups, or a project you marked read-only)."));
    }
    let name = prog_name(cx.m, cmd);
    let blocklist = limit_on(cx.cfg, "commands");
    if blocklist {
        if let Some(why) = tables()["neverPrograms"].get(&name).and_then(Value::as_str) {
            return Err(format!("{name} is never run by Bob: it {why}."));
        }
        if NO_SCRIPT_HOSTS.contains(&name.as_str()) {
            return Err(format!("{name} is never run by Bob: old script hosts make it too easy to hide what runs."));
        }
    }
    if limit_on(cx.cfg, "sendOut") {
        if let Some(why) = tables()["sendPrograms"].get(&name).and_then(Value::as_str) {
            return Err(format!("{name} isn't run while \"Don't send anything out\" is on: it {why}."));
        }
    }
    let all: Vec<String> = std::iter::once(cmd.to_string()).chain(args.iter().cloned()).collect();
    let line = all.iter().map(|a| quote_for_show(a)).collect::<Vec<_>>().join(" ");
    let why = text_problem(cx.cfg, &all.join(" "));
    if !why.is_empty() {
        return Err(format!("That command is refused: it {why}."));
    }
    let own: Vec<String> = [s(cx.cfg, "dataDir"), s(cx.cfg, "settingsFile")].into_iter().filter(|x| !x.is_empty()).collect();
    for a in &all {
        for piece in paths_in(cx.m, a, cwd) {
            // Looking at \\server\share to check it would already reach that computer, from outside the sandbox.
            if cx.m.job_box.is_some() && piece.starts_with("\\\\") {
                return Err("That command names another computer, and this job has no network.".into());
            }
            if is_sensitive(cx, &piece) {
                return Err("That command touches a file with keys or passwords, which stays off-limits to Bob.".into());
            }
            if own.iter().any(|d| is_inside(cx.m, d, &piece)) {
                return Err("That command touches Bob's own settings folder, which he can't change himself.".into());
            }
        }
    }
    let ext = ext_of(cmd);
    let interp = INTERPRETERS.contains(&name.as_str());
    let script_arg = if interp { args.iter().find(|a| SCRIPT_EXT.contains(&ext_of(a).as_str())) } else { None };
    let mut file = String::new();
    if SCRIPT_EXT.contains(&ext.as_str()) || script_arg.is_some() {
        file = js::ps(&js::resolve(&Path::new(cwd).join(script_arg.map(String::as_str).unwrap_or(cmd))));
        if is_sensitive(cx, &file) {
            return Err("That script is in a secret file, which stays off-limits to Bob.".into());
        }
        match std::fs::read(&file) {
            Ok(b) => {
                let body = String::from_utf8_lossy(&b[..b.len().min(1_000_000)]).into_owned();
                let inside = text_problem(cx.cfg, &body);
                if !inside.is_empty() {
                    let base = Path::new(&file).file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
                    return Err(format!("The script {base} is refused: it {inside}."));
                }
            }
            Err(_) if SCRIPT_EXT.contains(&ext.as_str()) => return Err(format!("The script {file} doesn't exist.")),
            Err(_) => {}
        }
    }
    if (ext == ".bat" || ext == ".cmd") && args.iter().any(|a| a.chars().any(|c| "&|<>^%!\"\r\n".contains(c))) {
        return Err("Arguments to a .bat or .cmd file may not contain & | < > ^ % ! or quotes (Windows would read them as commands).".into());
    }
    if name == "cmd" && args.iter().any(|a| crate::agent::jsre::test(r"^\/[a-z]$", "i", a) && !crate::agent::jsre::test(r"^\/[cdsq]$", "i", a)) {
        return Err("Only cmd /c (run one command) is allowed.".into());
    }
    let kind = if SCRIPT_EXT.contains(&ext.as_str()) {
        "script"
    } else if interp {
        "interpreter"
    } else {
        "program"
    };
    Ok(CmdOk { line, kind, file })
}

// ---------------------------------------------------------------- connected apps (mcp.js)

/// The NFKD form slug needs (from Node's own Unicode tables, rest-tables.mjs).
fn nfkd(c: char) -> Option<&'static str> {
    let mut b = [0u8; 4];
    tables()["nfkd"].get(&*c.encode_utf8(&mut b)).and_then(Value::as_str)
}

/// mcp.js slug: lower case, NFKD, runs of anything but a-z and 0-9 as "-", at most 40 characters.
pub fn slug(v: &str) -> String {
    let lower = v.to_lowercase();
    let mut t = String::new();
    for c in lower.chars() {
        match nfkd(c) {
            Some(d) => t.push_str(d),
            None => t.push(c),
        }
    }
    let mut out = String::new();
    let mut dash = false;
    for c in t.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    js::slice(out.trim_matches('-'), 40)
}

fn plain_name(v: Option<&Value>) -> String {
    let t: String = js::string_or_empty(v).chars().filter(|c| !matches!(c, '\u{0}'..='\u{1f}' | '<' | '>')).collect();
    js::slice(js::trim(&t), 40)
}

/// mcp.js cleanServer.
pub fn clean_server(sv: &Value) -> Value {
    let name = Some(plain_name(sv.get("name"))).filter(|n| !n.is_empty()).unwrap_or("App".into());
    let url = match sv.get("url").and_then(Value::as_str) {
        Some(u) if crate::agent::jsre::test(r"^https?:\/\/[^\s]+$", "i", js::trim(u)) => js::slice(js::trim(u), 300),
        _ => String::new(),
    };
    let id = [slug(&js::string_or_empty(sv.get("id"))), slug(&name)].into_iter().find(|x| !x.is_empty()).unwrap_or("app".into());
    let has_url = !url.is_empty();
    let args: Vec<Value> = if has_url { vec![] } else { js::concat_list(sv.get("args")).iter().filter_map(Value::as_str).filter(|a| !a.contains('\0')).map(|a| json!(js::slice(a, 1000))).take(50).collect() };
    let cwd = match sv.get("cwd").and_then(Value::as_str) {
        Some(c) if !has_url && js::is_abs(c) => js::slice(c, 400),
        _ => String::new(),
    };
    let tools: Vec<Value> = match sv.get("tools").and_then(Value::as_array) {
        Some(t) => t
            .iter()
            .filter(|t| truthy(Some(t)) && t.get("name").is_some_and(Value::is_string))
            .take(300)
            .map(|t| json!({ "name": js::slice(t["name"].as_str().unwrap(), 120), "what": js::slice(&js::string_or_empty(t.get("what")), 240), "readOnly": t.get("readOnly") == Some(&json!(true)), "risky": t.get("risky") == Some(&json!(true)), "code": t.get("code") == Some(&json!(true)) }))
            .collect(),
        None => vec![],
    };
    let checked = js::number(sv.get("checked"));
    let mut env = Map::new();
    if !has_url {
        if let Some(e) = sv.get("env").filter(|e| e.is_object() || e.is_array()) {
            for (k, v) in js::spread(Some(e)).into_iter().take(30) {
                if crate::agent::jsre::test(r"^[A-Za-z_][A-Za-z0-9_]{0,63}$", "", &k) {
                    if let Some(t) = v.as_str() {
                        env.insert(k, json!(js::slice(t, 2000)));
                    }
                }
            }
        }
    }
    json!({
        "id": id, "name": name, "url": url,
        "cmd": if has_url { String::new() } else { js::slice(js::trim(&js::string_or_empty(sv.get("cmd"))), 400) },
        "args": args, "cwd": cwd, "env": env, "on": sv.get("on") == Some(&json!(true)), "tools": tools,
        "checked": if checked.is_nan() || checked == 0.0 { json!(0) } else { js::num(checked) },
        "error": js::slice(&js::string_or_empty(sv.get("error")), 400),
    })
}

/// mcp.js loadServers. The env values stay as they are on disk (Settings only shows their names).
pub fn load_servers(cfg: &Value) -> Vec<Value> {
    let Some(j) = js::read_json_strict(&data(cfg, "mcp-servers.json")) else { return vec![] };
    let Some(list) = j.get("servers").and_then(Value::as_array) else { return vec![] };
    // A server that is null or not an object fails cleanServer's reads only when it is null.
    if list.iter().any(Value::is_null) {
        return vec![];
    }
    list.iter().map(clean_server).take(20).collect()
}

/// The host name of an address, as `new URL(u).hostname` gives it for the addresses cleanServer lets in.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or("");
    let host = if auth.starts_with('[') { auth.split(']').next().map(|h| format!("{h}]"))? } else { auth.split(':').next().unwrap_or("").to_string() };
    (!host.is_empty()).then(|| host.to_lowercase())
}

/// mcp.js addressProblem.
pub fn address_problem(cfg: &Value, url: &str) -> String {
    let Some(host) = host_of(url) else { return "That address isn't valid.".into() };
    if !crate::agent::jsre::test(r"^https?:", "i", url) {
        return "The address must start with http:// or https://.".into();
    }
    if limit_on(cfg, "sendOut") && !crate::agent::jsre::test(r"^(localhost|127(?:\.\d{1,3}){3}|\[::1\]|::1)$", "i", &host) {
        return format!("{host} isn't on this replicant matrix, and \"Don't send anything out\" is on. Bob only talks to apps on this replicant matrix (localhost or 127.0.0.1) while it is.");
    }
    String::new()
}

/// mcp.js serverProblem.
pub fn server_problem(cx: &Cx, sv: &Value) -> String {
    let url = s(sv, "url");
    if !url.is_empty() {
        return address_problem(cx.cfg, &url);
    }
    let cwd = Some(s(sv, "cwd")).filter(|c| !c.is_empty()).unwrap_or_else(|| js::ps(&cx.m.home_dir));
    check_command(cx, &sv["cmd"], &sv["args"], &cwd).err().unwrap_or_default()
}

/// mcp.js uvFound: Bob's own uv ('own'), one on this computer's PATH or usual places ('pc'), or ''.
pub fn uv_found(cfg: &Value, m: &Machine) -> &'static str {
    let win = m.os() == "win";
    if truthy(get(cfg, "agentDir")) && js::exists(&Path::new(&s(cfg, "agentDir")).join("audio-workshop").join(m.exe_name("uvx"))) {
        return "own";
    }
    let key = m.env.keys().find(|k| k.to_uppercase() == "PATH").cloned().unwrap_or("PATH".into());
    let delim = if win { ';' } else { ':' };
    let mut dirs: Vec<String> = m.env(&key).unwrap_or("").split(delim).filter(|d| !d.is_empty()).map(String::from).collect();
    let h = &m.home_dir;
    let extra: Vec<PathBuf> = if win {
        let appdata = m.env("APPDATA").filter(|a| !a.is_empty()).map(PathBuf::from).unwrap_or_else(|| h.join("AppData").join("Roaming"));
        vec![h.join(".local").join("bin"), h.join(".cargo").join("bin"), appdata.join("npm")]
    } else {
        vec![h.join(".local").join("bin"), h.join(".cargo").join("bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into(), "/usr/bin".into(), "/bin".into()]
    };
    for d in extra {
        let d = js::ps(&d);
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    let exts: Vec<String> = if win { m.env("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD").split(';').filter(|e| !e.is_empty()).map(str::to_lowercase).collect() } else { vec![String::new()] };
    for d in dirs {
        for e in &exts {
            if (m.outside_exists)(&Path::new(&d).join(format!("uvx{e}"))) {
                return "pc";
            }
        }
    }
    ""
}

/// Bob's MCP presets (mcp.js MCP_PRESETS), with Lightsmith's own Blender add-on (agent/blender.rs) in place of the
/// third-party one, which checks for updates and sends usage pings (the owner's no-data-out rule, Dec 7, 2026).
pub fn mcp_presets() -> Value {
    let mut p = tables()["mcpPresets"].clone();
    p["blender"] = crate::agent::blender::preset();
    p
}

/// An id for a new app that no other has.
pub fn unique_id(list: &[Value], id: &str) -> String {
    let mut out = id.to_string();
    let mut n = 2;
    while list.iter().any(|s| s["id"] == json!(out)) {
        out = format!("{id}-{n}");
        n += 1;
    }
    out
}

/// mcp.js mcpView: each app, with whether Lightsmith has it started now.
pub fn mcp_view(cx: &Cx) -> Value {
    let live = crate::agent::mcp_hand::live_servers();
    let servers: Vec<Value> = load_servers(cx.cfg)
        .into_iter()
        .map(|mut sv| {
            let keys: Vec<Value> = sv["env"].as_object().map(|e| e.keys().map(|k| json!(k)).collect()).unwrap_or_default();
            let problem = server_problem(cx, &sv);
            sv["env"] = Value::Array(keys);
            sv["running"] = json!(live.iter().any(|id| sv["id"] == json!(id)));
            sv["problem"] = json!(problem);
            sv
        })
        .collect();
    json!({ "servers": servers, "presets": mcp_presets(), "idleMin": tables()["mcpIdleMin"], "uv": uv_found(cx.cfg, cx.m), "way3d": crate::agent::blender::way(cx.cfg) })
}

// ---------------------------------------------------------------- Sort and rename examples (sort-names.js)

fn safe_part(v: &str) -> String {
    let re = |src: &str, flags: &str, t: &str, with: &str| crate::agent::jsre::replace(src, flags, t, with);
    let mut t = re(r"[\x00-\x1f\x7f]", "g", v, "");
    t = t.replace(':', " - ");
    t = re(r"[\\/]", "g", &t, "-");
    t = re(r#"[*?"<>|]"#, "g", &t, "");
    t = js::trim(&re(r"\s+", "g", &t, " ")).to_string();
    t = re(r"^[.\s]+|[.\s]+$", "g", &t, "");
    if crate::agent::jsre::test(r"^(con|prn|aux|nul|com\d|lpt\d)$", "i", &t) {
        t = format!("_{t}");
    }
    if js::len16(&t) > 120 {
        t = js::trim(&js::slice(&t, 120)).to_string();
    }
    t
}

fn tidy_part(v: &str) -> String {
    let re = |src: &str, t: &str, with: &str| crate::agent::jsre::replace(src, "g", t, with);
    let t = re(r"\(\s*\)|\[\s*\]|\{\s*\}", v, "");
    let t = re(r"\s+", &t, " ");
    let t = re(r"(\s*-\s*){2,}", &t, " - ");
    js::trim(&re(r"^[\s\-_.]+|[\s\-_]+$", &t, "")).to_string()
}

/// fillPattern.
pub fn fill_pattern(pattern: &str, info: &Map<String, Value>) -> Option<Vec<String>> {
    let tokens = tables()["tokens"].as_object().unwrap();
    let fallback = |k: &str| match k {
        "artist" | "albumartist" => "Unknown artist",
        "album" => "Unknown album",
        "show" => "Unknown show",
        _ => "",
    };
    let numbers = ["track", "disc", "season", "episode", "month", "day"];
    let tok = crate::agent::jsre::js(r"\{(\w+)(?::(\d))?\}", "g");
    let mut out = vec![];
    for raw in crate::agent::jsre::js(r"[\\/]+", "").split(pattern) {
        let raw = raw.unwrap_or("");
        let filled = tok.replace_all(raw, |c: &fancy_regex::Captures| {
            let k = c[1].to_lowercase();
            if !tokens.contains_key(&k) {
                return c[0].to_string();
            }
            let empty = |v: Option<&Value>| v.is_none_or(|v| v.is_null() || v == "");
            let mut v = info.get(&k);
            if empty(v) && k == "albumartist" {
                v = info.get("artist");
            }
            let mut text = if empty(v) { fallback(&k).to_string() } else { js::string(v) };
            let width = c.get(2).map(|p| p.as_str().parse::<usize>().unwrap()).unwrap_or(if numbers.contains(&k.as_str()) { 2 } else { 0 });
            if width > 0 && !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) && text.len() < width {
                text = format!("{}{text}", "0".repeat(width - text.len()));
            }
            safe_part(&text)
        });
        let part = safe_part(&tidy_part(&filled));
        if !part.is_empty() {
            out.push(part);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// sort-names.js ruleFor: the first rule that takes a file (ext like ".mp3"; episode: the name has an episode number).
pub fn rule_for(rules: &[Value], ext: &str, episode: bool) -> Option<Value> {
    let e = ext.to_lowercase();
    rules
        .iter()
        .find(|r| r["on"] == true && js::truthy(r.get("pattern")) && r["exts"].as_array().is_some_and(|x| x.iter().any(|y| y == e.as_str())) && (r["when"] != "episode" || episode) && (r["when"] != "notEpisode" || !episode))
        .cloned()
}

/// exampleFor: what a rule makes of a typical file of its kind.
pub fn example_for(rule: &Value) -> String {
    let e = rule["exts"].as_array().and_then(|x| x.first()).and_then(Value::as_str).unwrap_or("").to_string();
    let t = tables();
    let has = |k: &str| t[k].as_array().unwrap().iter().any(|x| x == e.as_str());
    let kind = if has("audio") { "music" } else if has("video") { "video" } else { "photo" };
    let mut sample = js::spread(t["sample"].get(kind));
    sample.insert("folder".into(), json!("Downloads"));
    sample.insert("n".into(), json!("1"));
    sample.insert("ext".into(), json!(if e.len() > 1 { e[1..].to_string() } else { "file".into() }));
    if rule["when"] == "notEpisode" {
        sample.insert("name".into(), json!("the.lighthouse.2019"));
    }
    match fill_pattern(rule["pattern"].as_str().unwrap_or(""), &sample) {
        Some(parts) => format!("{}{e}", parts.join("/")),
        None => String::new(),
    }
}

// ---------------------------------------------------------------- the view

/// hands.js handsView with nothing running. Err is the message Node answers 500 with.
pub fn view(cx: &Cx) -> Result<Value, String> {
    let cfg = cx.cfg;
    let journal = journal(cfg)?;
    let set = settings(cfg);
    let own_ro = str_list(get(cfg, "ownReadOnlyRoots"));
    let read_only: Vec<String> = str_list(get(cfg, "readOnlyRoots")).into_iter().filter(|f| !own_ro.contains(f)).collect();
    let limits: Vec<Value> = tables()["limits"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, l)| {
            let mut o = Map::new();
            o.insert("id".into(), json!(id));
            o.extend(l.as_object().unwrap().clone());
            Value::Object(o)
        })
        .collect();
    let examples: Map<String, Value> = set["sortRules"].as_array().unwrap().iter().map(|r| (s(r, "id"), json!(example_for(r)))).collect();
    // The tool runner keeps a tool off the internet unless its card says yes (agent/sandbox.rs: fetch is its own).
    let net_guard = true;
    let packs_folder = if truthy(get(cfg, "innDir")) { js::ps(&Path::new(&s(cfg, "innDir")).join("tool-packs")) } else { String::new() };
    Ok(json!({
        "candidates": folder_candidates(cx),
        "settings": set,
        "hands": hands_here(cx.m.os()),
        "limits": limits,
        "readOnly": read_only,
        "roots": hands_roots(cx),
        "recipes": recipes(cfg),
        "journal": journal,
        "runs": runs(cfg),
        "running": crate::agent::hands_run::running_now(),
        "office": office_view(cfg, cx.m),
        "selfTools": { "tools": self_tools(cfg), "max": tables()["maxTools"], "sandbox": sandbox_seen(), "netGuard": net_guard },
        "mcp": mcp_view(cx),
        "packs": { "packs": packs(cfg), "max": tables()["maxPacks"], "folder": packs_folder, "netGuard": net_guard },
        "browser": { "available": crate::agent::browser_hand::find_browser(cx.m).is_some(), "eyes": js::string_or_empty(js::at(cfg, &["models", "eyes"])), "eyesCheck": js::at(cfg, &["hands", "eyesCheck"]) != Some(&json!(false)) },
        "sort": { "tokens": tables()["tokens"], "examples": examples },
    }))
}

/// The sandbox as last probed (agent/sandbox.rs): { ok, net } or { ok: false, why }, null before any probe.
fn sandbox_seen() -> Value {
    match crate::agent::sandbox::probed() {
        None => Value::Null,
        Some(h) if h.ok => json!({ "ok": true, "net": h.net }),
        Some(h) => json!({ "ok": false, "why": h.why }),
    }
}

/// POST /api/hands/sandbox: probe the sandbox again (Check the sandbox on the Tools page).
pub fn post_sandbox(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    let cfg = b.cfg();
    crate::agent::sandbox::holds(&b.machine, &crate::agent::maker_hand::tools_dir(&cfg), true);
    let cx = Cx { cfg: &cfg, m: &b.machine, config_file: b.home.config_file.clone() };
    let mut head = Map::new();
    head.insert("sandbox".into(), sandbox_seen());
    with_view(&cx, head)
}

/// GET /api/hands.
pub fn get_hands(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let cx = Cx { cfg: &cfg, m: &b.machine, config_file: b.home.config_file.clone() };
    match view(&cx) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(500, &e),
    }
}

/// The answer to a click on the Tools page: the note, then the whole Hands view (hands-routes.js `{ note, ...handsView }`).
fn with_view(cx: &Cx, mut head: Map<String, Value>) -> Reply {
    match view(cx) {
        Ok(Value::Object(v)) => {
            head.extend(v);
            Reply::ok(Value::Object(head))
        }
        Ok(_) => Reply::ok(Value::Object(head)),
        Err(e) => Reply::err(500, &e),
    }
}

/// hands-routes.js: Hands are changed only on this computer itself.
fn refused_from_afar(c: &Call) -> Option<Reply> {
    (!c.local).then(|| Reply::err(403, "Hands can only be changed on this computer itself."))
}

/// POST /api/hands/packs: tool packs from other people (agent/packs_hand.rs). { add: the full path of a folder or .zip }
/// comes in switched off; { id, on } switches one; { id, remove } throws it away (to the Recycle Bin); { id, tool, code }
/// answers that tool's code.
pub fn post_packs(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    use crate::agent::packs_hand as packs;
    let cfg = b.cfg();
    let cx = Cx { cfg: &cfg, m: &b.machine, config_file: b.home.config_file.clone() };
    let body = c.body.clone().unwrap_or(json!({}));
    let px = packs::Px { cfg: &cfg, m: &b.machine, outside: Some(b.outside.as_ref()), now: js::now_ms() };
    let id = if truthy(body.get("id")) { js::string(body.get("id")) } else { String::new() };
    if !id.is_empty() && truthy(body.get("code")) {
        let tool = js::string_or_empty(body.get("tool"));
        return match packs::pack_code(&cfg, &id, &tool) {
            Ok(code) => Reply::ok(json!({ "id": body["id"], "tool": body.get("tool").cloned().unwrap_or(Value::Null), "code": code })),
            Err(e) => Reply::err(409, &e),
        };
    }
    let mut note = String::new();
    if let Some(src) = body.get("add").and_then(Value::as_str) {
        match packs::add_pack(&px, src) {
            Ok((p, updated)) => {
                crate::logbook::log(&cfg, "hands", &format!("tool pack {} (switched off): {} {} by {}", if updated { "updated" } else { "added" }, js::string(p.get("name")), js::string(p.get("version")), js::string(p.get("by"))));
                note = format!("{} {}, switched off. Look at what it adds (Show code on each tool), then switch it on.", if updated { "Updated" } else { "Added" }, js::string(p.get("name")));
            }
            Err(e) => {
                let mut head = Map::new();
                head.insert("note".into(), json!(e.note));
                head.insert("problems".into(), json!(e.problems));
                return with_view(&cx, head);
            }
        }
    } else if !id.is_empty() && truthy(body.get("remove")) {
        if let Err(e) = packs::remove_pack(&px, &id) {
            return Reply::err(409, &e);
        }
        crate::logbook::log(&cfg, "hands", &format!("tool pack removed: {id}"));
        note = "Removed.".into();
    } else if !id.is_empty() && body.get("on").is_some() {
        let on = body["on"] == json!(true);
        match packs::set_pack_on(&px, &id, on) {
            Ok(p) => {
                let name = js::string(p.get("name"));
                crate::logbook::log(&cfg, "hands", &format!("tool pack {name} switched {}", if on { "on" } else { "off" }));
                note = if on { format!("On. Lightsmith asks before every use of {name}'s tools.") } else { "Off.".into() };
            }
            // Bob answers the refusal as the note; the Tools page shows an error as one, in red.
            Err(e) => return Reply::err(409, &e),
        }
    }
    let mut head = Map::new();
    head.insert("note".into(), json!(note));
    with_view(&cx, head)
}

/// POST /api/hands/mytools: the tools the Maker made (agent/maker_hand.rs). { name, code } answers its code;
/// { name, remove } puts it on the Recently deleted shelf for 30 days; { name, on } switches it.
pub fn post_mytools(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = refused_from_afar(c) {
        return r;
    }
    use crate::agent::maker_hand as maker;
    let cfg = b.cfg();
    let cx = Cx { cfg: &cfg, m: &b.machine, config_file: b.home.config_file.clone() };
    let body = c.body.clone().unwrap_or(json!({}));
    let name = js::string_or_empty(body.get("name"));
    let done = if truthy(body.get("code")) {
        return match maker::tool_code(&cfg, &name) {
            Ok(code) => Reply::ok(json!({ "name": name, "code": code })),
            Err(e) => Reply::err(409, &e),
        };
    } else if truthy(body.get("remove")) {
        maker::delete_tool(&cfg, &name, js::now_ms() as i64).map(|_| format!("deleted {name} (your click; on the shelf 30 days)"))
    } else if let Some(on) = body.get("on") {
        let on = on == &json!(true);
        maker::set_tool_on(&cfg, &name, on).map(|_| format!("{name} turned {} (your click)", if on { "on" } else { "off" }))
    } else {
        Ok(String::new())
    };
    match done {
        Ok(line) => {
            if !line.is_empty() {
                crate::logbook::log(&cfg, "selftools", &line);
            }
            match view(&cx) {
                Ok(v) => Reply::ok(v),
                Err(e) => Reply::err(500, &e),
            }
        }
        Err(e) => Reply::err(409, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_third_party_blender_add_on_is_never_offered() {
        let p = mcp_presets();
        assert!(p["blender"]["url"].as_str().unwrap().starts_with("http://127.0.0.1:"), "our own add-on");
        assert!(!p["blender"].to_string().contains("blender-mcp"), "it sends usage data");
        assert!(p.get("unreal").is_some(), "the other presets stay");
    }

    #[test]
    fn slugs_fold_accents_as_node_does() {
        assert_eq!(slug("Blender MCP"), "blender-mcp");
        assert_eq!(slug("Café"), "cafe");
        assert_eq!(slug("résumé"), "re-sume");
        assert_eq!(slug("x²"), "x2");
        assert_eq!(slug("  --  "), "");
    }

    #[test]
    fn commands_are_quoted_for_the_card() {
        assert_eq!(quote_for_show(""), "\"\"");
        assert_eq!(quote_for_show("a b"), "\"a b\"");
        assert_eq!(quote_for_show("say\"hi\";"), "\"say\\\"hi\\\";\"");
        assert_eq!(quote_for_show("plain"), "plain");
    }

    #[test]
    fn examples_follow_the_default_rules() {
        let rules = settings(&json!({}))["sortRules"].clone();
        let ex: Vec<String> = rules.as_array().unwrap().iter().map(example_for).collect();
        assert_eq!(ex[0], "Queen/A Night at the Opera/11 Bohemian Rhapsody.mp3");
        assert_eq!(ex[1], "Star Trek/Season 01/Star Trek - S01E04.mp4");
    }

    #[test]
    fn a_pack_comes_in_off_and_goes_out_again_and_made_tools_switch() {
        let root = std::env::temp_dir().join(format!("ls-hands-posts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
        let cfg = json!({});
        std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.join("home")), &cfg), Machine::test());
        let pack = root.join("given/word-tools");
        std::fs::create_dir_all(pack.join("tools")).unwrap();
        std::fs::write(pack.join("bob-pack.json"), json!({ "bobPack": 1, "id": "word-tools", "name": "Word tools", "what": "Counts the words in a text.", "by": "Someone", "version": "1.0.0", "tools": [{ "name": "word_count", "what": "Counts the words in a text.", "file": "tools/word_count.mjs", "inputs": { "text": { "type": "string" } } }] }).to_string()).unwrap();
        std::fs::write(pack.join("tools/word_count.mjs"), "export async function run(input) { return String(input.text).split(' ').length; }\n").unwrap();
        // The folder picked may hold the pack's own folder (how most zips come).
        let r = post_packs(&b, &Call::post("/api/hands/packs", json!({ "add": js::ps(&root.join("given")) })));
        assert_eq!(r.status, 200);
        assert_eq!(r.body["note"], "Added Word tools, switched off. Look at what it adds (Show code on each tool), then switch it on.", "{:?}", r.body["problems"]);
        assert_eq!(r.body["packs"]["packs"][0]["state"], "off", "{}", r.body["packs"]);
        let r = post_packs(&b, &Call::post("/api/hands/packs", json!({ "id": "word-tools", "tool": "word_count", "code": true })));
        assert!(r.body["code"].as_str().unwrap().starts_with("export async function run"));
        let r = post_packs(&b, &Call::post("/api/hands/packs", json!({ "add": "relative/path" })));
        assert_eq!(r.body["note"], "Give the full path of the pack's folder or .zip file.");
        let mut far = Call::post("/api/hands/packs", json!({ "id": "word-tools", "remove": true }));
        far.local = false;
        assert_eq!(post_packs(&b, &far).status, 403);
        let r = post_packs(&b, &Call::post("/api/hands/packs", json!({ "id": "word-tools", "remove": true })));
        assert_eq!(r.body["note"], "Removed.");
        assert_eq!(r.body["packs"]["packs"], json!([]));
        // A made tool: switched off and on, its code, then onto the shelf.
        let dir = root.join("home/inn/tools/word_count");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tool.mjs"), "export async function run() { return 1; }\n").unwrap();
        std::fs::write(dir.join("tool.json"), json!({ "name": "word_count", "what": "Counts words." }).to_string()).unwrap();
        let hashes = hash_files(&dir);
        std::fs::write(root.join("home/inn/bob/selftools.json"), json!({ "word_count": { "on": true, "what": "Counts words.", "hashes": hashes } }).to_string()).unwrap();
        let r = post_mytools(&b, &Call::post("/api/hands/mytools", json!({ "name": "word_count", "on": false })));
        assert_eq!(r.status, 200);
        assert_eq!(r.body["selfTools"]["tools"][0]["state"], "off");
        let r = post_mytools(&b, &Call::post("/api/hands/mytools", json!({ "name": "word_count", "code": true })));
        assert_eq!(r.body["code"], "export async function run() { return 1; }\n");
        let r = post_mytools(&b, &Call::post("/api/hands/mytools", json!({ "name": "word_count", "remove": true })));
        assert_eq!(r.status, 200);
        assert_eq!(post_mytools(&b, &Call::post("/api/hands/mytools", json!({ "name": "word_count", "remove": true }))).status, 409);
        let _ = std::fs::remove_dir_all(&root);
    }

}
