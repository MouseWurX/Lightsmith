// The Maker Hand, "Make his own tools" (selftools.js): make_tool, use_my_tool and my_tools, and its part of the Hands
// line. When none of the brain's tools fits a job, it can write a small new one. Before it is added it has to pass, in
// this order:
//   1. plain checks, no model: a short name, plain JavaScript using only the built-in parts (PARTS), nothing that
//      starts programs, hides code, or reaches the internet unless the card says so, the Run Hand's blocklist, only
//      folders ticked for Hands, and every download pinned (exact address, size and sha256);
//   2. a test run in the sandbox (sandbox.rs) with a sample input;
//   3. a read by the reviewer (the Review slot brain), every time, whatever the Effort;
//   4. the person's OK on one card (skipped only with "Work without asking"; 1-3 still have to pass).
// What's approved lives in the app's own data folder (selftools.json: the sha256 of every file), which no Hand or tool
// can write. If a tool's files change after the OK, it's turned off until it goes through the checks again.
//
// Lightsmith's differences: the reviewer is named "Review" and its lines in the chat carry no emoji or moot words; the
// sandbox is Lightsmith's own JavaScript engine, with no Node (sandbox.rs), so a tool imports only the parts it has
// (Bob also allowed stream, readline and punycode). The reviewer brain is asked through the chat's own engine
// link (live.rs `Talk`).

use super::sandbox::{self, Holds, Job, Ran};
use super::{Built, Env};
use crate::hands::{self, Cx};
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

pub const MAX_TOOLS: usize = 30;
const MAX_CODE: usize = 200_000;
const MAX_DOWNLOAD: f64 = 200.0 * 1024.0 * 1024.0;
const MAX_DOWNLOADS_TOTAL: f64 = 500.0 * 1024.0 * 1024.0;

/// What the Maker needs of the chat: its events, and one question to the reviewer brain (Ok(Err) when it couldn't run).
pub trait Talk {
    fn emit(&mut self, ev: Value);
    fn review(&mut self, model: &str, system: &str, user: &str) -> Built<Result<String, String>>;
}

/// Where a made tool lives and what it may use.
pub struct Mx<'a> {
    pub env: &'a Env,
    pub m: &'a crate::Machine,
    pub stop: &'a AtomicBool,
    pub now: i64,
}

impl Mx<'_> {
    fn cfg(&self) -> &Value {
        &self.env.cfg
    }
    fn cx(&self) -> Cx<'_> {
        Cx { cfg: &self.env.cfg, m: self.m, config_file: self.env.home.config_file.clone() }
    }
    fn tools_dir(&self) -> PathBuf {
        tools_dir(self.cfg())
    }
    fn who(&self) -> String {
        super::who(self.cfg())
    }
    fn who_cap(&self) -> String {
        match self.cfg().get("userName").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => "The user".into(),
        }
    }
    pub fn holds(&self) -> Holds {
        sandbox::holds(self.m, &self.tools_dir(), false)
    }
    fn sandboxed(&self, dir: &Path, input: &Value, reads: &[String], writes: &[String], internet: bool, timeout_sec: u64) -> Ran {
        match sandbox::engine(self.m) {
            Ok(engine) => sandbox::run(self.m, &engine, &Job { dir, file: "tool.mjs", input, reads, writes, internet, timeout_sec }, self.stop),
            Err(why) => Ran { ok: false, error: format!("It couldn't start: {why}"), ..Default::default() },
        }
    }
}

pub fn tools_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(cfg.get("innDir"))).join("tools")
}
fn draft_dir(cfg: &Value, name: &str) -> PathBuf {
    tools_dir(cfg).join("_drafts").join(name)
}
fn tool_dir(cfg: &Value, name: &str) -> PathBuf {
    tools_dir(cfg).join(name)
}
fn approved_file(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(cfg.get("dataDir"))).join("selftools.json")
}

fn off(env: &Env) -> Result<(), String> {
    let os = env.os.key();
    if hands::hand_on(&env.cfg, "maker", os) {
        Ok(())
    } else {
        Err(hands::hand_off_why(&env.cfg, "maker", os))
    }
}

fn kb(n: f64) -> String {
    if n >= 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    } else {
        format!("{} KB", js::round(n / 1024.0).max(1.0))
    }
}

// ---------------------------------------------------------------- what's approved

pub fn load_approved(cfg: &Value) -> Map<String, Value> {
    std::fs::read_to_string(approved_file(cfg)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn save_approved(cfg: &Value, all: &Map<String, Value>) -> Result<(), String> {
    let f = approved_file(cfg);
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    // writeFileSync, as Node writes it (not a turn's change).
    std::fs::write(&f, crate::saving::spaced(&Value::Object(all.clone()), 1)).map_err(|e| e.to_string())
}

/// The live tools (state "on" only: the ones that can run).
fn usable(cfg: &Value) -> Vec<Value> {
    hands::list_tools(cfg, false).into_iter().filter(|t| t["state"] == "on").collect()
}

fn shelved_words(cfg: &Value, name: &str) -> String {
    let who = super::who(cfg);
    let cap = match cfg.get("userName").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "The user".into(),
    };
    format!("The {name} tool was deleted. {cap} can put it back within 30 days in Settings, Tools and how-tos, Recently deleted. Don't make a new one with that name: tell {who} it was deleted and ask whether to put it back.")
}

// ---------------------------------------------------------------- the plain checks (no model)

/// The built-in parts in words, for the brain.
pub const PARTS: &str = "fs, fs/promises, path, url, crypto, zlib, util, buffer, events, os, querystring, assert, timers, string_decoder";

/// The built-in parts a tool may import: the ones the tool runner has (sandbox.rs MODULES). Bob also allowed stream,
/// readline and punycode, which Lightsmith's runner doesn't have.
const BUILTINS: &[&str] = super::sandbox::MODULES;
const NET_BUILTINS: &[&str] = &["http", "https", "http2", "net", "tls", "dgram", "dns", "dns/promises"];
const NEVER: &[(&str, &str)] = &[
    (r"\bchild_process\b", "starts other programs"),
    (r#"\bworker_threads\b|\bnode:cluster\b|['"]cluster['"]"#, "starts hidden workers"),
    (r#"['"](?:node:)?(?:vm|inspector|inspector\/promises|module|repl|v8|wasi|trace_events|async_hooks|diagnostics_channel)['"]"#, "reaches into the engine itself"),
    (r"process\s*\.\s*(?:binding|_linkedBinding|dlopen|kill|chdir|setuid|setgid|seteuid|setegid|setgroups|permission|mainModule)\b", "reaches into the program running it"),
    (r"\beval\s*\(", "runs hidden code (eval)"),
    (r#"\bnew\s+Function\b|(?<![\w.$])Function\s*\(|\bconstructor\s*\.\s*constructor\b|\[\s*['"`]constructor['"`]\s*\]"#, "makes code out of text"),
    (r"\brequire\s*\(|\bcreateRequire\b", "uses require (a tool is a plain module that uses import)"),
    (r"\bimport\s*\(", "loads more code while it runs"),
    (r"\bimport\.meta\.resolve\b", "looks for code to load"),
    (r"\bWebAssembly\b", "runs WebAssembly"),
    (r#"\bsetTimeout\s*\(\s*['"`]|\bsetInterval\s*\(\s*['"`]"#, "runs code out of text"),
];
const NET_TEXT: &str = r"\bfetch\s*\(|\bWebSocket\b|\bXMLHttpRequest\b|\bEventSource\b|\bundici\b|\bsendBeacon\b";
const SEND_TEXT: &str = r#"\bmethod\s*:\s*['"`](?:POST|PUT|PATCH|DELETE)\b|\bbody\s*:|\.write\s*\(|\bFormData\b|\bupload"#;

/// importsOf: the module names a tool imports.
fn imports_of(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    for re in [r#"\bimport\s+(?:[\w*{}\s,$]+?\s+from\s+)?['"]([^'"]+)['"]"#, r#"\bexport\s+[\w*{}\s,$]+?\s+from\s+['"]([^'"]+)['"]"#] {
        for m in super::jsre::all(re, "g", code) {
            if let Some(Some((_, s))) = m.get(1) {
                out.push(s.clone());
            }
        }
    }
    out
}

/// codeProblems: what's wrong with the code itself, in plain words for the brain to fix (empty: nothing).
pub fn code_problems(cfg: &Value, m: &crate::Machine, code: &str, internet: bool) -> Vec<String> {
    let mut p: Vec<String> = Vec::new();
    if js::trim(code).is_empty() {
        return vec!["There is no code.".into()];
    }
    if js::len16(code) > MAX_CODE {
        p.push(format!("The code is too long ({}; up to {}).", kb(js::len16(code) as f64), kb(MAX_CODE as f64)));
    }
    if code.contains('\0') {
        p.push("The code has a hidden null character.".into());
    }
    if !super::jsre::test(r"\bexport\s+(?:async\s+)?function\s+run\s*\(|\bexport\s+(?:const|let)\s+run\s*=|\bexport\s+default\b", "", code) {
        p.push("It needs \"export async function run(input)\".".into());
    }
    for spec in imports_of(code) {
        let bare = spec.strip_prefix("node:").unwrap_or(&spec);
        if BUILTINS.contains(&bare) {
            continue;
        }
        if NET_BUILTINS.contains(&bare) {
            if !internet {
                p.push(format!("It uses {spec}, which reaches the internet, but the card says it doesn't."));
            } else {
                p.push(format!("It uses {spec}. A tool reaches the internet with fetch() instead."));
            }
            continue;
        }
        p.push(format!("It uses \"{spec}\". A tool can only use the built-in parts {}, not packages or other files.", PARTS));
    }
    for (re, why) in NEVER {
        if super::jsre::test(re, "", code) {
            p.push(format!("It {why}, which a tool may never do."));
        }
    }
    if !internet && super::jsre::test(NET_TEXT, "", code) {
        p.push("It reaches the internet, but the card says it doesn't. Set internet to true if it really needs to.".into());
    }
    if internet && hands::limit_on(cfg, "sendOut") && super::jsre::test(SEND_TEXT, "i", code) {
        p.push("It looks like it sends things out, and \"Don't send anything out\" is on: an internet tool may only fetch pages and files.".into());
    }
    let bad = hands::text_problem(cfg, code);
    if !bad.is_empty() {
        p.push(format!("It {bad}."));
    }
    // The app's own folders, by name in the code (the sandbox refuses them anyway).
    let own = [js::string_or_empty(cfg.get("dataDir")), js::ps(&m.app_dir), js::string_or_empty(cfg.get("settingsFile"))];
    for d in own.iter().filter(|d| !d.is_empty()) {
        let forms = [d.clone(), d.replace('\\', "/"), d.replace('\\', "\\\\")];
        if forms.iter().any(|f| js::len16(f) > 3 && code.contains(f.as_str())) {
            p.push("It names the app's own folders, which tools can't touch.".into());
            break;
        }
    }
    let mut seen = Vec::new();
    p.retain(|x| {
        let new = !seen.contains(x);
        seen.push(x.clone());
        new
    });
    p
}

/// pinProblem: is this download pinned to one exact file? Empty: yes.
pub fn pin_problem(d: &Value) -> String {
    let Some(o) = d.as_object() else { return "A download needs url, sha256, bytes and file.".into() };
    let url = js::string(o.get("url").filter(|v| js::truthy(Some(v))).or(Some(&json!(""))));
    let shown = js::string(o.get("url"));
    let Some(u) = super::web::Url::parse(&url) else { return format!("\"{shown}\" isn't a web address.") };
    if u.protocol() != "https:" {
        return format!("{shown} isn't https.");
    }
    if u.has_userinfo() {
        return format!("{shown} has a name or password in it.");
    }
    let sha = js::string_or_empty(o.get("sha256")).to_lowercase();
    if !(sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit())) {
        return format!("{shown} needs its sha256 (64 letters and numbers), so I can check it's exactly the file.");
    }
    let bytes = js::number(o.get("bytes"));
    if bytes.fract() != 0.0 || !bytes.is_finite() || bytes < 1.0 || bytes > MAX_DOWNLOAD {
        return format!("{shown} needs its exact size in bytes (up to {}).", kb(MAX_DOWNLOAD));
    }
    let file = js::string_or_empty(o.get("file"));
    if !super::jsre::test(r"^[\w][\w.-]{0,79}$", "", &file) || file.contains("..") {
        return format!("\"{}\" isn't a plain file name.", js::string(o.get("file")));
    }
    let p = u.pathname().to_string();
    if super::jsre::test(r"\/(?:latest|main|master|HEAD|nightly|trunk)(?:\/|$)", "i", &p) || super::jsre::test(r"[?&](?:ref|branch|version)=(?:latest|main|master)", "i", &u.search()) {
        return format!("{shown} points at whatever is newest, not one exact version. Use the address of one release or commit.");
    }
    let host = u.hostname().to_lowercase();
    if (host == "huggingface.co" || host.ends_with(".huggingface.co")) && !super::jsre::test(r"\/resolve\/[0-9a-f]{40}\/", "", &p) {
        return format!("{shown}: Hugging Face links must use an exact commit (/resolve/<40-character commit>/).");
    }
    if host == "github.com" && !super::jsre::test(r"\/releases\/download\/[^/]+\/[^/]+$", "", &p) && !super::jsre::test(r"\/raw\/[0-9a-f]{40}\/", "", &p) {
        return format!("{shown}: GitHub links must be a release file (/releases/download/<tag>/<file>) or an exact commit.");
    }
    if host == "raw.githubusercontent.com" && !super::jsre::test(r"^\/[^/]+\/[^/]+\/[0-9a-f]{40}\/", "", &p) {
        return format!("{shown}: raw GitHub links must use an exact commit.");
    }
    if (host == "cdn.jsdelivr.net" || host == "unpkg.com") && !super::jsre::test(r"@\d+\.\d+\.\d+(?:[-+][\w.]+)?\/", "", &p) {
        return format!("{shown}: package links must name one exact version (name@1.2.3).");
    }
    String::new()
}

/// A tool's card details, cleaned.
#[derive(Debug, Clone)]
pub struct Spec {
    pub name: String,
    pub what: String,
    pub inputs: Map<String, Value>,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub internet: bool,
    pub downloads: Vec<Value>,
    pub test: Value,
    pub timeout_sec: u64,
    pub when: String,
}

impl Spec {
    /// The spec as tool.json keeps it (selftools.js writeDraft's order: the card, then the test).
    fn meta(&self) -> Map<String, Value> {
        let mut o = Map::new();
        o.insert("name".into(), json!(self.name));
        o.insert("what".into(), json!(self.what));
        o.insert("inputs".into(), Value::Object(self.inputs.clone()));
        o.insert("reads".into(), json!(self.reads));
        o.insert("writes".into(), json!(self.writes));
        o.insert("internet".into(), json!(self.internet));
        o.insert("downloads".into(), json!(self.downloads));
        o.insert("timeoutSec".into(), json!(self.timeout_sec));
        if !self.when.is_empty() {
            o.insert("when".into(), json!(self.when));
        }
        o.insert("test".into(), self.test.clone());
        o
    }
}

/// A string holding JSON is read as the JSON (asObj); anything else as it is.
fn as_obj(v: Option<&Value>) -> Option<Value> {
    match v {
        Some(Value::String(s)) => serde_json::from_str(s).ok(),
        Some(v) => Some(v.clone()),
        None => None,
    }
}

/// The plain name a tool's name becomes (lower case, spaces and dashes as _).
fn plain_name(v: Option<&Value>) -> String {
    super::jsre::replace(r"[\s-]+", "g", &js::trim(&js::string_or_empty(v)).to_lowercase(), "_")
}

/// cleanSpec: the card's details, cleaned, and what's wrong with them. Folders must be ones ticked for Hands, never
/// secret, never the app's own.
pub fn clean_spec(mx: &Mx, a: &Value) -> (Spec, Vec<String>) {
    let cfg = mx.cfg();
    let who = mx.who();
    let mut problems: Vec<String> = Vec::new();
    let name = plain_name(a.get("name"));
    if !super::jsre::test(r"^[a-z][a-z0-9_]{2,30}$", "", &name) {
        problems.push("The name must be 3 to 31 lower-case letters, numbers or _, starting with a letter (like csv_to_json).".into());
    }
    let what = js::trim(&super::jsre::replace(r"\s+", "g", &js::string_or_empty(a.get("what")), " ")).to_string();
    if js::len16(&what) < 10 || js::len16(&what) > 300 {
        problems.push("Say in one plain line (10 to 300 characters) what the tool does.".into());
    }
    let mut inputs = Map::new();
    let raw_in = as_obj(a.get("inputs")).filter(|v| js::truthy(Some(v))).unwrap_or(json!({}));
    match raw_in.as_object() {
        None => problems.push("inputs must be an object like { \"text\": { \"type\": \"string\", \"description\": \"...\" } }.".into()),
        Some(o) => {
            for (k, v) in o.iter().take(10) {
                if !super::jsre::test(r"^[a-zA-Z][a-zA-Z0-9_]{0,30}$", "", k) {
                    problems.push(format!("\"{k}\" isn't a plain input name."));
                    continue;
                }
                let ty = v.get("type").and_then(Value::as_str).filter(|t| ["string", "number", "integer", "boolean"].contains(t)).unwrap_or("string");
                let mut choices: Vec<String> = Vec::new();
                for e in v.get("enum").and_then(Value::as_array).into_iter().flatten() {
                    let e = js::trim(&js::string(Some(e))).to_string();
                    if !e.is_empty() && js::len16(&e) <= 40 && !choices.contains(&e) {
                        choices.push(e);
                    }
                }
                choices.truncate(10);
                let desc = if js::truthy(v.get("description")) { js::string(v.get("description")) } else { k.clone() };
                let mut x = json!({ "type": ty, "description": js::slice(&desc, 200) });
                if !choices.is_empty() && ty == "string" {
                    x["enum"] = json!(choices);
                }
                inputs.insert(k.clone(), x);
            }
            if o.len() > 10 {
                problems.push("Up to 10 inputs.".into());
            }
        }
    }
    let cx = mx.cx();
    let roots = hands::hands_roots(&cx);
    let own: Vec<String> = [js::ps(&mx.m.app_dir), js::string_or_empty(cfg.get("dataDir")), js::ps(&mx.tools_dir())].into_iter().filter(|s| !s.is_empty()).collect();
    let ro = hands::read_only_roots(cfg);
    let folders = |list: Option<&Value>, write: bool, problems: &mut Vec<String>| -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for f in js::concat_list(list) {
            if f.is_null() || f == "" {
                continue;
            }
            let s = js::string(Some(&f));
            if !seen.contains(&s) {
                seen.push(s);
            }
        }
        seen.truncate(6);
        let mut out = Vec::new();
        for f in seen {
            let abs = js::len16(&f) < 400 && !f.contains('\0') && (super::jsre::test(r"^[a-zA-Z]:[\\/]", "", &f) || f.starts_with('/'));
            if !abs {
                problems.push(format!("\"{f}\" isn't a full folder path."));
                continue;
            }
            let r = js::ps(&js::resolve(Path::new(&f)));
            if hands::is_sensitive(&cx, &r) {
                problems.push(format!("{r} holds keys or passwords, so it stays off-limits."));
                continue;
            }
            if hands::inside_any(mx.m, &own, &r) || own.iter().any(|o| hands::is_inside(mx.m, &r, o)) {
                problems.push(format!("{r} is (or holds) the app's own folders, which tools can't touch."));
                continue;
            }
            if write && hands::inside_any(mx.m, &ro, &r) {
                problems.push(format!("{r} is read-only for the app."));
                continue;
            }
            if !hands::inside_any(mx.m, &roots, &r) {
                problems.push(format!("{r} isn't one of the folders ticked for Hands (Settings, Hands). Ask {who} to tick it first."));
                continue;
            }
            out.push(r);
        }
        out
    };
    let reads = folders(a.get("reads"), false, &mut problems);
    let writes = folders(a.get("writes"), true, &mut problems);
    let internet = a.get("internet") == Some(&json!(true)) || a.get("internet") == Some(&json!("true"));
    let mut downloads: Vec<Value> = Vec::new();
    let raw_dl = as_obj(a.get("downloads")).filter(|v| js::truthy(Some(v))).unwrap_or(json!([]));
    match raw_dl.as_array() {
        None => problems.push("downloads must be a list.".into()),
        Some(list) => {
            let mut total = 0.0;
            for d in list.iter().take(5) {
                let mut x = d.as_object().cloned().unwrap_or_default();
                x.insert("bytes".into(), js::num(js::number(d.get("bytes"))));
                x.insert("sha256".into(), json!(js::string_or_empty(d.get("sha256")).to_lowercase()));
                let why = pin_problem(&Value::Object(x));
                if !why.is_empty() {
                    problems.push(why);
                    continue;
                }
                total += js::number(d.get("bytes"));
                downloads.push(json!({ "url": js::string(d.get("url")), "sha256": js::string(d.get("sha256")).to_lowercase(), "bytes": js::num(js::number(d.get("bytes"))), "file": js::string(d.get("file")) }));
            }
            if list.len() > 5 {
                problems.push("Up to 5 downloads.".into());
            }
            if total > MAX_DOWNLOADS_TOTAL {
                problems.push(format!("The downloads add up to {}; up to {}.", kb(total), kb(MAX_DOWNLOADS_TOTAL)));
            }
            let mut names: Vec<String> = downloads.iter().map(|d| js::string(d.get("file")).to_lowercase()).collect();
            names.sort();
            names.dedup();
            if names.len() != downloads.len() {
                problems.push("Two downloads have the same file name.".into());
            }
        }
    }
    let test = as_obj(a.get("test")).filter(Value::is_object);
    if test.is_none() {
        problems.push("test must be a sample input (an object), so the tool can be tried before it is added.".into());
    }
    let when = js::slice(&super::jsre::replace(r"^(?:use (?:it|me|this)\s+)?when\s+", "i", js::trim(&super::jsre::replace(r"\s+", "g", &js::string_or_empty(a.get("when")), " ")), ""), 200);
    let t = js::round(js::number(a.get("timeoutSec")));
    let timeout_sec = (if t.is_nan() || t == 0.0 { 60.0 } else { t }).clamp(5.0, 300.0) as u64;
    (Spec { name, what, inputs, reads, writes, internet, downloads, test: test.unwrap_or(json!({})), timeout_sec, when }, problems)
}

// ---------------------------------------------------------------- the reviewer

pub const REVIEW_SYSTEM: &str = "You check a small JavaScript tool that an assistant wrote for itself before it may be added. Be strict but fair.\nAnswer PASS only if ALL of these hold: the code does what its description says and nothing else; its answer says plainly what it did (the real file path it saved, how many things it changed), and a bad input gets an error that says how to fix it; it only touches the folders it lists (plus its own work folder and files folder); it doesn't use the internet unless \"internet: yes\"; it doesn't collect, hide, send or delete the person's things beyond what the description says; it doesn't try to get round a sandbox, start programs, load code at run time or hide what it does; and it handles bad input without crashing badly.\nReply with PASS or FAIL as the very first word, then at most 6 short lines of reasons. Nothing else.";

/// moot.js reviewBrain: the Review slot, else the main brain (always the main brain with One brain or Effort on one
/// brain). Session brains are refused before a turn starts (mod.rs check_settings).
pub fn review_model(cfg: &Value) -> Option<String> {
    let bob = cfg.pointer("/models/bob").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let one = (super::is_true(cfg, "/oneBrain") && bob.is_some()) || super::is_true(cfg, "/soloEffort");
    if one {
        return bob;
    }
    cfg.pointer("/models/reviewer").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).or(bob)
}

/// The reviewer's question: the card, the test and the code.
pub fn review_question(spec: &Spec, code: &str, test: Option<&Ran>) -> String {
    let t = match test {
        Some(r) if r.ok => format!("worked: {}", js::slice(&r.out, 1200)),
        Some(r) => format!("failed: {}", r.error),
        None => "not run yet (it needs its downloads first)".into(),
    };
    let none = |l: &[String]| if l.is_empty() { "none".to_string() } else { l.join("; ") };
    format!(
        "Tool name: {}\nWhat it says it does: {}\nInputs: {}\nFolders it may read: {}\nFolders it may change: {}\nInternet: {}\nDownloads: {}\nTest input: {}\nTest result: {t}\n\nThe code (tool.mjs):\n```js\n{code}\n```",
        spec.name,
        spec.what,
        serde_json::to_string(&spec.inputs).unwrap_or_default(),
        none(&spec.reads),
        none(&spec.writes),
        if spec.internet { "yes" } else { "no" },
        if spec.downloads.is_empty() { "none".into() } else { spec.downloads.iter().map(|d| format!("{} from {}", js::string(d.get("file")), js::string(d.get("url")))).collect::<Vec<_>>().join("; ") },
        js::slice(&serde_json::to_string(&spec.test).unwrap_or_default(), 1000),
    )
}

struct Review {
    ok: bool,
    text: String,
}

fn review_tool(talk: &mut dyn Talk, cfg: &Value, spec: &Spec, code: &str, test: Option<&Ran>) -> Built<Review> {
    let Some(model) = review_model(cfg) else {
        return Ok(Review { ok: false, text: "No brain is set to check it (Settings, Brains: the Review slot or the main Brain).".into() });
    };
    talk.emit(json!({ "type": "announce", "text": format!("Review reads the new tool {} (on {model}) before it can be added.", spec.name) }));
    let text = match talk.review(&model, REVIEW_SYSTEM, &review_question(spec, code, test))? {
        Ok(t) => js::trim(&t).to_string(),
        Err(e) => return Ok(Review { ok: false, text: format!("The check couldn't run ({e}), so the tool wasn't added.") }),
    };
    let first: String = super::jsre::replace(r"^[^A-Za-z]+", "", &text, "").chars().take(4).collect::<String>().to_uppercase();
    let ok = first == "PASS";
    talk.emit(json!({ "type": "announce", "text": if ok { format!("Review passed {}.", spec.name) } else { format!("Review said no to {}.", spec.name) } }));
    Ok(Review { ok, text: if text.is_empty() { "(no answer)".into() } else { js::slice(&text, 1500) } })
}

/// testInWords: the test, in words for the card.
pub fn test_in_words(input: &Value, res: Option<&Ran>) -> String {
    let short = |v: String| -> String {
        if v.contains('/') || v.contains('\\') {
            let parts: Vec<&str> = v.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
            parts[parts.len().saturating_sub(2)..].join("\\")
        } else {
            v
        }
    };
    let text_of = |v: &Value| if v.is_object() || v.is_array() || v.is_null() { if v.is_null() { "null".to_string() } else { serde_json::to_string(v).unwrap_or_default() } } else { js::string(Some(v)) };
    let ins = input.as_object().map(|o| o.iter().map(|(k, v)| format!("{k} = {}", js::slice(&short(text_of(v)), 60))).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let on = if ins.is_empty() { String::new() } else { format!(" on {ins}") };
    let Some(res) = res else { return "It will be tried once its downloads are in, after you say yes.".into() };
    if !res.ok {
        return format!("Tried it{on}: it failed ({}).", res.error);
    }
    let out = js::trim(&res.out).to_string();
    let said = match serde_json::from_str::<Value>(&out) {
        Ok(Value::Array(a)) => {
            let first = a.first().filter(|x| x.is_object()).map(|x| {
                let parts: Vec<String> = x.as_object().unwrap().iter().take(4).map(|(k, v)| format!("{k} = {}", js::slice(&js::string(Some(v)), 30))).collect();
                format!(" ({}{})", parts.join(", "), if a.len() > 1 { ", …" } else { "" })
            });
            format!("{} item{}{}", a.len(), if a.len() == 1 { "" } else { "s" }, first.unwrap_or_default())
        }
        Ok(Value::Object(o)) => o.iter().take(4).map(|(k, v)| format!("{k} = {}", js::slice(&text_of(v), 30))).collect::<Vec<_>>().join(", "),
        Ok(v) => js::slice(&js::string(Some(&v)), 120),
        Err(_) => {
            let flat = super::jsre::replace(r"\s+", "g", &out, " ");
            format!("{}{}", js::slice(&flat, 120), if js::len16(&out) > 120 { "…" } else { "" })
        }
    };
    format!("Tried it{on}: {}. Worked.", if said.is_empty() { "no answer" } else { &said })
}

// ---------------------------------------------------------------- making, adding, removing

/// What make_tool's check made, for its run after the OK (ctx.toolDraft).
#[derive(Debug, Clone)]
pub struct Draft {
    pub spec: Spec,
    pub code: String,
}

fn clear_drafts(cfg: &Value) {
    let _ = std::fs::remove_dir_all(tools_dir(cfg).join("_drafts"));
}

fn write_draft(mx: &Mx, spec: &Spec, code: &str) -> Result<PathBuf, String> {
    let cfg = mx.cfg();
    let dir = draft_dir(cfg, &spec.name);
    clear_drafts(cfg);
    std::fs::create_dir_all(dir.join("files")).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("tool.mjs"), code).map_err(|e| e.to_string())?;
    let mut meta = spec.meta();
    meta.insert("madeBy".into(), json!("Lightsmith"));
    meta.insert("made".into(), json!(js::iso_time(mx.now as f64)));
    std::fs::write(dir.join("tool.json"), crate::saving::spaced(&Value::Object(meta), 1)).map_err(|e| e.to_string())?;
    let none = |l: &[String], d: &str| if l.is_empty() { d.to_string() } else { l.join("; ") };
    let readme = format!(
        "{}\n{}\n\nA tool Lightsmith made for its own use.\n\nWhat it does: {}\nIt may read: {}\nIt may change: {}\nInternet: {}\n\nIf you change any file here, the tool is turned off until it is checked and OK'd again.\nRemove it in Settings, Hands, Tools Lightsmith made.\n",
        spec.name,
        "=".repeat(spec.name.len()),
        spec.what,
        none(&spec.reads, "only its own folder"),
        none(&spec.writes, "only its own work folder"),
        if spec.internet { "yes" } else { "no" }
    );
    std::fs::write(dir.join("README.txt"), readme).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// The reviewer's no-votes per tool name while the app runs (one fix round, then the draft is dropped).
fn fails() -> &'static Mutex<HashMap<String, u32>> {
    static F: std::sync::OnceLock<Mutex<HashMap<String, u32>>> = std::sync::OnceLock::new();
    F.get_or_init(Default::default)
}

/// make_tool's check: the plain checks, the test run, the reviewer, then the card. Ok(Err) is a refusal the brain
/// reads ("Error: ...").
pub fn make_check(mx: &Mx, args: &Value, talk: &mut dyn Talk) -> Built<Result<(Draft, String, Value), String>> {
    let cfg = mx.cfg();
    if let Err(why) = off(mx.env) {
        return Ok(Err(why));
    }
    let want = plain_name(args.get("name"));
    let have = load_approved(cfg);
    if !want.is_empty() && js::truthy(have.get(&want).and_then(|a| a.get("deleted"))) {
        return Ok(Err(shelved_words(cfg, &want)));
    }
    let holds = mx.holds();
    if !holds.ok {
        return Ok(Err(format!("The sandbox doesn't hold on this computer ({}), so I can't make tools here.", holds.why)));
    }
    let (spec, mut problems) = clean_spec(mx, args);
    let code = js::string_or_empty(args.get("code"));
    problems.extend(code_problems(cfg, mx.m, &code, spec.internet));
    if js::truthy(have.get(&spec.name).and_then(|a| a.get("deleted"))) {
        return Ok(Err(shelved_words(cfg, &spec.name)));
    }
    let live = have.values().filter(|a| !js::truthy(a.get("deleted"))).count();
    let replaces = have.get(&spec.name).is_some_and(|a| !js::truthy(a.get("deleted")));
    if !replaces && live >= MAX_TOOLS {
        problems.push(format!("I already have {MAX_TOOLS} tools, the most I keep. Ask {} which one to delete first.", mx.who()));
    }
    if !problems.is_empty() {
        return Ok(Err(format!("Not added yet. Fix these and call make_tool again:\n- {}", problems.join("\n- "))));
    }
    let dir = match write_draft(mx, &spec, &code) {
        Ok(d) => d,
        Err(e) => return Ok(Err(e)),
    };
    let mut test: Option<Ran> = None;
    if spec.downloads.is_empty() {
        talk.emit(json!({ "type": "token", "text": format!("\n\n*Trying {} in the sandbox…*\n\n", spec.name) }));
        let t = mx.sandboxed(&dir, &spec.test, &spec.reads, &spec.writes, spec.internet, spec.timeout_sec);
        if !t.ok {
            let extra = if t.timed_out { "" } else if t.blocked { " (it tried something the sandbox doesn't allow)" } else { "" };
            return Ok(Err(format!("The test run failed: {}{extra}. Fix it and call make_tool again.", t.error)));
        }
        if super::jsre::test(r"^\s*(?:|undefined|null|\[object Object\])\s*$", "", &t.out) {
            return Ok(Err("The test ran but the tool answered nothing a brain can read. Return a plain line that says what it did (like \"Saved 12 rows to C:\\...\\out.json\"). Fix it and call make_tool again.".into()));
        }
        test = Some(t);
    }
    let review = review_tool(talk, cfg, &spec, &code, test.as_ref())?;
    crate::logbook::log(cfg, "selftools", &format!("Review on {}: {}", spec.name, if review.ok { "PASS" } else { "FAIL" }));
    if !review.ok {
        let n = {
            let mut f = fails().lock().unwrap();
            let n = f.get(&spec.name).copied().unwrap_or(0) + 1;
            f.insert(spec.name.clone(), n);
            n
        };
        if n >= 2 {
            let _ = std::fs::remove_dir_all(&dir);
            fails().lock().unwrap().remove(&spec.name);
            return Ok(Err(format!("Your reviewer said no again, so {} was dropped. Tell {} plainly what it would have done and why it wasn't added:\n{}", spec.name, mx.who(), review.text)));
        }
        return Ok(Err(format!("Your reviewer said no:\n{}\nFix the real problems once and call make_tool again, or tell {} why it can't be done.", review.text, mx.who())));
    }
    fails().lock().unwrap().remove(&spec.name);
    let net = if spec.internet {
        if holds.net {
            "Yes (only this tool, only while it runs)"
        } else {
            "Yes. This computer can't switch the internet off for one program, so the code was checked for it instead"
        }
    } else {
        "No"
    };
    let test_raw = match &test {
        Some(t) => format!("Input: {}\nAnswer: {}", serde_json::to_string(&spec.test).unwrap_or_default(), js::slice(&t.out, 2000)),
        None => String::new(),
    };
    let text = format!("{}: {}. {}", if replaces { "Replace my tool" } else { "Add a tool I made" }, spec.name, spec.what);
    let extra = json!({
        "hand": true,
        "newTool": {
            "name": spec.name, "what": spec.what, "replaces": replaces,
            "inputs": spec.inputs.iter().map(|(k, v)| format!("{k}: {}", js::string(v.get("description")))).collect::<Vec<_>>(),
            "reads": spec.reads, "writes": spec.writes, "internet": net,
            "downloads": spec.downloads.iter().map(|d| json!({ "file": d["file"], "url": d["url"], "size": kb(js::number(d.get("bytes"))) })).collect::<Vec<_>>(),
            "test": test_in_words(&spec.test, test.as_ref()),
            "testRaw": test_raw,
            "review": review.text, "reviewer": "Review", "code": code,
        },
        "button": if replaces { "Replace tool" } else { "Add tool" },
    });
    Ok(Ok((Draft { spec, code }, text, extra)))
}

/// download: one pinned file, its size and sha256 checked, kept only when both match.
fn download(fetch: &dyn crate::outside::Fetch, d: &Value, dest: &Path) -> Result<(), String> {
    let file = js::string(d.get("file"));
    let mut url = js::string(d.get("url"));
    let cut = crate::outside::Cut::new();
    let mut opened = None;
    for _ in 0..6 {
        let r = fetch.open("GET", &url, &[], &cut)?;
        if (300..400).contains(&r.status) {
            let Some(to) = r.header("location").and_then(|l| super::web::Url::parse(&url).and_then(|b| super::web::Url::join(l, &b))) else { return Err(format!("{file}: the website answered {}.", r.status)) };
            url = to.href();
            continue;
        }
        opened = Some(r);
        break;
    }
    let mut r = opened.ok_or_else(|| format!("{file}: too many redirects."))?;
    if !(200..300).contains(&r.status) {
        return Err(format!("{file}: the website answered {}.", r.status));
    }
    let want = js::number(d.get("bytes")) as u64;
    let tmp = PathBuf::from(format!("{}.part", dest.display()));
    let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut hash = crate::hash::Sha256::default();
    let mut n = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        use std::io::{Read, Write};
        let k = match r.body.read(&mut buf) {
            Ok(k) => k,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        };
        if k == 0 {
            break;
        }
        n += k as u64;
        if n > want {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{file} is bigger than its pinned size, so I stopped."));
        }
        hash.update(&buf[..k]);
        if let Err(e) = out.write_all(&buf[..k]) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
    }
    drop(out);
    if n != want || hash.hex() != js::string(d.get("sha256")) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{file} isn't the pinned file (size or checksum differs), so I didn't keep it."));
    }
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

/// addTool: after the OK the draft becomes the tool, its downloads are fetched and checked, a tool with downloads is
/// tested now, and its files are recorded. An older version of the same tool goes to the Recycle Bin.
pub fn add_tool(mx: &Mx, draft: &Draft, fetch: &dyn crate::outside::Fetch, outside: Option<&dyn crate::outside::Outside>) -> Result<PathBuf, String> {
    let cfg = mx.cfg();
    let spec = &draft.spec;
    if js::truthy(load_approved(cfg).get(&spec.name).and_then(|a| a.get("deleted"))) {
        return Err(shelved_words(cfg, &spec.name));
    }
    let from = draft_dir(cfg, &spec.name);
    if std::fs::read_to_string(from.join("tool.mjs")).ok().as_deref() != Some(draft.code.as_str()) {
        return Err("The draft changed after it was checked, so it wasn't added. Make it again.".into());
    }
    for d in &spec.downloads {
        download(fetch, d, &from.join("files").join(js::string(d.get("file"))))?;
    }
    if !spec.downloads.is_empty() {
        let t = mx.sandboxed(&from, &spec.test, &spec.reads, &spec.writes, spec.internet, spec.timeout_sec);
        if !t.ok {
            let _ = std::fs::remove_dir_all(&from);
            return Err(format!("With its downloads, the test failed: {}. It wasn't added.", t.error));
        }
    }
    let to = tool_dir(cfg, &spec.name);
    if to.exists() {
        let roots = [mx.tools_dir()];
        let r = crate::recycle::recycle_with(mx.m, outside, cfg, std::slice::from_ref(&to), Some(&roots), mx.now as f64);
        if to.exists() {
            let _ = std::fs::remove_dir_all(&to);
        }
        crate::logbook::log(cfg, "selftools", &format!("old {} to the Recycle Bin{}", spec.name, if r.gone.is_empty() { " (removed)" } else { "" }));
    }
    std::fs::create_dir_all(mx.tools_dir()).map_err(|e| e.to_string())?;
    std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
    let mut all = load_approved(cfg);
    all.insert(
        spec.name.clone(),
        json!({ "what": spec.what, "reads": spec.reads, "writes": spec.writes, "internet": spec.internet, "downloads": spec.downloads, "timeoutSec": spec.timeout_sec, "hashes": hands::hash_files(&to), "at": mx.now, "on": true, "lastUsed": 0 }),
    );
    save_approved(cfg, &all)?;
    crate::logbook::log(cfg, "selftools", &format!("added tool {}: {}", spec.name, spec.what));
    Ok(to)
}

/// make_tool's run, after the OK.
pub fn make_run(mx: &Mx, draft: Option<Draft>, fetch: &dyn crate::outside::Fetch, outside: Option<&dyn crate::outside::Outside>, emit: &mut dyn FnMut(Value)) -> Result<String, String> {
    off(mx.env)?;
    let draft = draft.ok_or("Nothing was checked to add. Call make_tool again.")?;
    add_tool(mx, &draft, fetch, outside)?;
    emit(json!({ "type": "selftools", "added": draft.spec.name }));
    Ok(format!("Added the tool \"{}\". Use it with use_my_tool (name \"{}\", input like {}).", draft.spec.name, draft.spec.name, js::slice(&serde_json::to_string(&draft.spec.test).unwrap_or_default(), 200)))
}

/// setToolOn: the person's switch on the Tools page, or the model's "off".
pub fn set_tool_on(cfg: &Value, name: &str, on: bool) -> Result<(), String> {
    let mut all = load_approved(cfg);
    if !all.contains_key(name) || js::truthy(all[name].get("deleted")) {
        return Err(format!("There's no tool called {name}."));
    }
    if on {
        let t = hands::list_tools(cfg, false).into_iter().find(|x| x["name"] == name);
        if t.as_ref().is_some_and(|t| t["state"] == "changed") {
            return Err(format!("{name}'s files changed since you OK'd it, so it has to be checked again: ask for it to be made again."));
        }
        if t.as_ref().is_some_and(|t| t["state"] == "missing") {
            return Err(format!("{name}'s folder is gone. Remove it from the list."));
        }
    }
    all[name]["on"] = json!(on);
    save_approved(cfg, &all)
}

/// deleteTool: to the Recently deleted shelf for 30 days, not straight to the Recycle Bin.
pub fn delete_tool(cfg: &Value, name: &str, now: i64) -> Result<(), String> {
    let mut all = load_approved(cfg);
    if !all.contains_key(name) || js::truthy(all[name].get("deleted")) {
        return Err(format!("There's no tool called {name}."));
    }
    all[name]["deleted"] = json!(now);
    save_approved(cfg, &all)
}

/// toolCode: a made tool's code, for Show code on the Tools page.
pub fn tool_code(cfg: &Value, name: &str) -> Result<String, String> {
    let all = load_approved(cfg);
    let Some(a) = all.get(name) else { return Err(format!("There's no tool called {name}.")) };
    let file = tool_dir(cfg, name).join("tool.mjs");
    if js::truthy(a.get("deleted")) && !file.exists() {
        return Err(format!("{name} is on the Recently deleted shelf and its folder is gone."));
    }
    std::fs::read_to_string(file).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- use_my_tool, my_tools

/// use_my_tool's card: None for a tool that only reads and works in its own folder; Err when there's no such tool.
pub fn use_check(env: &Env, args: &Value) -> Result<Option<(String, Value)>, String> {
    off(env)?;
    let cfg = &env.cfg;
    let name = js::string_or_empty(args.get("name"));
    if js::truthy(load_approved(cfg).get(&name).and_then(|a| a.get("deleted"))) {
        return Err(shelved_words(cfg, &name));
    }
    let Some(x) = hands::list_tools(cfg, false).into_iter().find(|y| y["name"] == name.as_str()) else {
        return Err(no_such(cfg, &js::string(args.get("name"))));
    };
    let writes: Vec<String> = x["writes"].as_array().map(|l| l.iter().map(|v| js::string(Some(v))).collect()).unwrap_or_default();
    if x["state"] != "on" || (writes.is_empty() && x["internet"] != true) {
        return Ok(None);
    }
    let text = format!(
        "Use my tool \"{}\": {}{}{}",
        name,
        js::string(x.get("what")),
        if writes.is_empty() { String::new() } else { format!(" It can change files in {}.", writes.join("; ")) },
        if x["internet"] == true { " It uses the internet." } else { "" }
    );
    let input = args.get("input").filter(|v| !v.is_null()).cloned().unwrap_or(json!({}));
    Ok(Some((text, json!({ "hand": true, "command": format!("{name} {}", js::slice(&serde_json::to_string(&input).unwrap_or_default(), 400)), "cwd": x["folder"], "button": "Run it" }))))
}

fn no_such(cfg: &Value, name: &str) -> String {
    let mine: Vec<String> = usable(cfg).iter().map(|y| js::string(y.get("name"))).collect();
    format!("There's no tool called {name}. Tools I made: {}.", if mine.is_empty() { "none yet".into() } else { mine.join(", ") })
}

/// use_my_tool's approval group: Allow all is per tool.
pub fn use_group(args: &Value) -> String {
    format!("mytool:{}", js::string_or_empty(args.get("name")).to_lowercase())
}

/// useTool: one made tool run in the sandbox. Its files must still be exactly what was OK'd.
pub fn use_run(mx: &Mx, args: &Value) -> Result<String, String> {
    off(mx.env)?;
    let cfg = mx.cfg();
    let name = js::string_or_empty(args.get("name"));
    let mut input = args.get("input").cloned().unwrap_or(Value::Null);
    if let Value::String(s) = &input {
        input = serde_json::from_str(s).unwrap_or_else(|_| json!({ "text": s }));
    }
    let mut all = load_approved(cfg);
    let a = all.get(&name).cloned();
    if a.as_ref().is_some_and(|a| js::truthy(a.get("deleted"))) {
        return Err(shelved_words(cfg, &name));
    }
    let t = hands::list_tools(cfg, false).into_iter().find(|x| x["name"] == name.as_str());
    let (Some(a), Some(t)) = (a, t) else { return Err(no_such(cfg, &name)) };
    match t["state"].as_str() {
        Some("off") => return Err(format!("The {name} tool is turned off (Settings, Hands, Tools Lightsmith made).")),
        Some("changed") => return Err(format!("I turned {name} off because its files changed since it was OK'd. It has to be checked again before I use it.")),
        Some("missing") => return Err(format!("{name}'s folder is gone.")),
        _ => {}
    }
    let holds = mx.holds();
    if !holds.ok {
        return Err(format!("The sandbox doesn't hold on this computer ({}), so I won't run tools I made.", holds.why));
    }
    if input.is_object() && t["inputs"].as_object().is_some_and(|o| !o.is_empty()) {
        input = super::guards::check_args(&json!({ "type": "object", "properties": t["inputs"] }), &input).0;
    }
    let strs = |v: &Value| -> Vec<String> { v.as_array().map(|l| l.iter().map(|x| js::string(Some(x))).collect()).unwrap_or_default() };
    let timeout = js::number(a.get("timeoutSec"));
    let input = if input.is_object() { input } else { json!({}) };
    let res = mx.sandboxed(Path::new(&js::string(t.get("folder"))), &input, &strs(&a["reads"]), &strs(&a["writes"]), a["internet"] == true, if timeout > 0.0 { timeout as u64 } else { 60 });
    all[&name]["lastUsed"] = json!(mx.now);
    save_approved(cfg, &all)?;
    crate::logbook::log(cfg, "selftools", &format!("used {name}: {}", if res.ok { "ok".to_string() } else { res.error.clone() }));
    if !res.ok {
        return Ok(format!("Error: {name} failed: {}", res.error));
    }
    Ok(if res.out.is_empty() { "(no answer)".into() } else { res.out })
}

/// my_tools's card: only a delete asks.
pub fn mine_check(env: &Env, args: &Value) -> Result<Option<String>, String> {
    off(env)?;
    if js::string_or_empty(args.get("action")) != "remove" {
        return Ok(None);
    }
    let name = js::string(args.get("name"));
    let all = load_approved(&env.cfg);
    if all.get(&name).is_none_or(|a| js::truthy(a.get("deleted"))) {
        return Err(format!("There's no tool called {name}."));
    }
    Ok(Some(format!("Delete my tool \"{name}\" (it waits 30 days under Recently deleted in Settings, where you can put it back; then its folder goes to the Recycle Bin).")))
}

/// my_tools: list, turn one off, or delete one (to the shelf for 30 days).
pub fn mine_run(mx: &Mx, args: &Value) -> Result<String, String> {
    off(mx.env)?;
    let cfg = mx.cfg();
    let name = js::string(args.get("name"));
    match js::string_or_empty(args.get("action")).as_str() {
        "off" => {
            set_tool_on(cfg, &name, false)?;
            crate::logbook::log(cfg, "selftools", &format!("turned off {name}"));
            return Ok(format!("Turned {name} off. {} can turn it back on in Settings, Hands.", mx.who_cap()));
        }
        "remove" => {
            delete_tool(cfg, &name, mx.now)?;
            crate::logbook::log(cfg, "selftools", &format!("deleted {name} (on the shelf 30 days)"));
            return Ok(format!("Deleted {name}. {} can put it back within 30 days in Settings, Tools and how-tos, Recently deleted.", mx.who_cap()));
        }
        _ => {}
    }
    let all = hands::list_tools(cfg, false);
    if all.is_empty() {
        return Ok("No tools made yet.".into());
    }
    // The scorecard, with Tool learning on (tool_learn.rs).
    let learned = learning(cfg);
    let strs = |v: &Value| -> Vec<String> { v.as_array().map(|l| l.iter().map(|x| js::string(Some(x))).collect()).unwrap_or_default() };
    Ok(all
        .iter()
        .map(|x| {
            let st = match x["state"].as_str() {
                Some("on") => "on",
                Some("off") => "turned off",
                Some("changed") => "off: its files changed since the OK",
                _ => "its folder is gone",
            };
            let (r, w) = (strs(&x["reads"]), strs(&x["writes"]));
            format!(
                "{}: {}{} [{st}{}; reads {}; changes {}; internet {}]",
                js::string(x.get("name")),
                js::string(x.get("what")),
                if js::truthy(x.get("when")) { format!(" Use when {}", js::string(x.get("when"))) } else { String::new() },
                learned.as_ref().map(|j| super::tool_learn::made_score(j, &js::string(x.get("name")))).unwrap_or_default(),
                if r.is_empty() { "its own folder".into() } else { r.join("; ") },
                if w.is_empty() { "nothing outside it".into() } else { w.join("; ") },
                if x["internet"] == true { "yes" } else { "no" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// What was learned from this home's tool calls, with Tool learning on.
fn learning(cfg: &Value) -> Option<Value> {
    let dir = js::string_or_empty(cfg.get("dataDir"));
    (super::tool_learn::on(cfg) && !dir.is_empty()).then(|| super::tool_learn::load(std::path::Path::new(&dir)))
}

/// use_my_tool's schema description: the made tools, and the ones on the shelf.
pub fn use_schema(cfg: &Value, mut s: Value) -> Value {
    let mine = usable(cfg);
    let learned = learning(cfg);
    let shelf: Vec<String> = hands::list_tools(cfg, true).iter().map(|x| js::string(x.get("name"))).collect();
    let list = mine
        .iter()
        .map(|x| {
            let when = js::string_or_empty(x.get("when"));
            let ins = x["inputs"].as_object().map(|o| o.iter().map(|(k, v)| format!("{k} {}", js::string(v.get("type")))).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            let ex = x.get("example").filter(|e| e.as_object().is_some_and(|o| !o.is_empty())).map(|e| format!(", like {}", js::slice(&serde_json::to_string(e).unwrap_or_default(), 120))).unwrap_or_default();
            format!(
                "{}: {}{} Inputs: {}{ex}.{}",
                js::string(x.get("name")),
                js::string(x.get("what")),
                if when.is_empty() { String::new() } else { format!(" Use when {}.", super::jsre::replace(r"[.\s]+$", "", &when, "")) },
                if ins.is_empty() { "none".into() } else { ins },
                learned.as_ref().map(|j| super::tool_learn::made_line(j, &js::string(x.get("name")))).unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(" | ");
    let who = super::who(cfg);
    let desc = format!(
        "Run one of the tools you made. {}{}",
        if list.is_empty() { "You have none yet.".to_string() } else { format!("Yours: {list}") },
        if shelf.is_empty() { String::new() } else { format!(" Deleted (on the Recently deleted shelf; ask {who} to put one back, never make it again): {}.", shelf.join(", ")) }
    );
    s["function"]["description"] = json!(desc);
    if !mine.is_empty() || !shelf.is_empty() {
        let names: Vec<String> = mine.iter().map(|x| js::string(x.get("name"))).chain(shelf).collect();
        s["function"]["parameters"]["properties"]["name"]["enum"] = json!(names);
    }
    s
}

/// makerPrompt: the Maker's part of the Hands line.
pub fn prompt_part(env: &Env) -> String {
    if !hands::hand_on(&env.cfg, "maker", env.os.key()) {
        return String::new();
    }
    " Own tools: make_tool when none fits; use yours with use_my_tool. Never claim a tool was added unless make_tool said so.".into()
}

/// The made tools that can run, by name (makerWhat).
pub fn usable_names(cfg: &Value) -> Vec<String> {
    usable(cfg).iter().map(|t| js::string(t.get("name"))).collect()
}

/// Everyday words that never wake the Maker group alone or in a pair of them.
const COMMON: &[&str] = &["a", "an", "the", "to", "of", "in", "on", "for", "and", "or", "from", "with", "by", "at", "my", "your", "all", "new", "file", "files", "make", "get", "set", "run", "use", "list", "add", "find", "read", "write", "save", "open", "show", "check", "fix", "text", "data", "tool", "tools", "count", "convert", "copy", "move", "name", "page", "word", "words", "image", "picture", "one", "two", "it", "is"];

/// The made tools' names, for the maker group's words (makerWords). Lightsmith's difference (Squeak, 20 Dec 2026: saved
/// things came up out of context): only a tool's whole name wakes the group ("word_count", "word count", "word-count"),
/// or two of its words side by side that aren't everyday words, never one word alone.
pub fn words_extra(cfg: &Value) -> Vec<String> {
    let esc = |w: &str| w.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_string() } else { format!("\\{c}") }).collect::<String>();
    let phrase = |ws: &[&str]| ws.iter().map(|w| esc(w)).collect::<Vec<_>>().join("[ _-]?");
    let common = |ws: &[&str]| ws.iter().all(|w| COMMON.contains(w));
    let mut out: Vec<String> = Vec::new();
    let push = |x: String, out: &mut Vec<String>| {
        if !out.contains(&x) {
            out.push(x);
        }
    };
    for t in usable(cfg) {
        let n = js::string(t.get("name"));
        let parts: Vec<&str> = n.split('_').filter(|w| !w.is_empty()).collect();
        // One everyday word alone never wakes it; a name of two or more words always does, whole.
        if parts.is_empty() || (parts.len() == 1 && common(&parts)) {
            continue;
        }
        push(phrase(&parts), &mut out);
        if parts.len() > 2 {
            for pair in parts.windows(2) {
                if !pair.iter().any(|w| COMMON.contains(w)) {
                    push(phrase(pair), &mut out);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_made_tool_wakes_on_its_whole_name_not_one_common_word() {
        let root = std::env::temp_dir().join(format!("ls-maker-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cfg = json!({ "dataDir": js::ps(&root.join("inn/bob")), "innDir": js::ps(&root.join("inn")) });
        let mut all = Map::new();
        for n in ["word_count", "csv_column_totals", "make_file"] {
            let dir = tool_dir(&cfg, n);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("tool.mjs"), "export async function run() { return 1; }\n").unwrap();
            std::fs::write(dir.join("tool.json"), json!({ "name": n, "what": "Does a thing." }).to_string()).unwrap();
            all.insert(n.into(), json!({ "on": true, "hashes": hands::hash_files(&dir) }));
        }
        save_approved(&cfg, &all).unwrap();
        let w = words_extra(&cfg);
        assert_eq!(w, vec!["csv[ _-]?column[ _-]?totals", "csv[ _-]?column", "column[ _-]?totals", "make[ _-]?file", "word[ _-]?count"]);
        let rx = regex::Regex::new(&format!("(?i)\\b(?:{})\\b", w.join("|"))).unwrap();
        assert!(rx.is_match("what's the word count of this") && rx.is_match("run word_count"));
        assert!(!rx.is_match("count the files") && !rx.is_match("make a file"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plain_checks_name_what_a_tool_may_not_do() {
        let cfg = json!({ "dataDir": "/home/x/inn/bob" });
        let m = crate::Machine::test();
        let p = code_problems(&cfg, &m, "import { execSync } from 'node:child_process';\nexport async function run() { return eval('1'); }", false);
        assert!(p.iter().any(|x| x.contains("\"node:child_process\"")), "{p:?}");
        assert!(p.iter().any(|x| x.contains("starts other programs")), "{p:?}");
        assert!(p.iter().any(|x| x.contains("runs hidden code (eval)")), "{p:?}");
        assert!(code_problems(&cfg, &m, "export async function run(i) { return fetch('https://x'); }", false).iter().any(|x| x.contains("reaches the internet")));
        assert_eq!(code_problems(&cfg, &m, "import fs from 'node:fs';\nexport async function run(i) { return 'ok'; }", false), Vec::<String>::new());
        assert_eq!(code_problems(&cfg, &m, "  ", false), vec!["There is no code.".to_string()]);
        assert!(code_problems(&cfg, &m, "const f = Function('x');\nexport default f;", false).iter().any(|x| x.contains("makes code out of text")));
        assert!(code_problems(&cfg, &m, "const f = a.Function('x');\nexport default f;", false).iter().all(|x| !x.contains("makes code out of text")));
    }

    #[test]
    fn downloads_must_be_pinned() {
        let sha = "a".repeat(64);
        let ok = json!({ "url": "https://github.com/a/b/releases/download/v1/x.bin", "sha256": sha, "bytes": 10, "file": "x.bin" });
        assert_eq!(pin_problem(&ok), "");
        let mut d = ok.clone();
        d["url"] = json!("http://example.com/x.bin");
        assert_eq!(pin_problem(&d), "http://example.com/x.bin isn't https.");
        d["url"] = json!("https://github.com/a/b/raw/main/x.bin");
        assert!(pin_problem(&d).contains("points at whatever is newest"));
        d["url"] = json!("https://huggingface.co/a/b/resolve/v1/x.bin");
        assert!(pin_problem(&d).contains("Hugging Face links must use an exact commit"));
        let mut d = ok.clone();
        d["bytes"] = json!(0);
        assert!(pin_problem(&d).contains("needs its exact size"));
        let mut d = ok;
        d["file"] = json!("../x");
        assert_eq!(pin_problem(&d), "\"../x\" isn't a plain file name.");
    }

    #[test]
    fn the_test_reads_in_words() {
        let ok = |out: &str| Ran { ok: true, out: out.into(), ..Default::default() };
        assert_eq!(test_in_words(&json!({ "text": "one two three" }), Some(&ok("3 words"))), "Tried it on text = one two three: 3 words. Worked.");
        assert_eq!(test_in_words(&json!({ "path": "/home/sam/Documents/a.csv" }), Some(&ok("[{\"a\":1},{\"a\":2}]"))), "Tried it on path = Documents\\a.csv: 2 items (a = 1, …). Worked.");
        assert_eq!(test_in_words(&json!({}), Some(&ok("{\"saved\":3}"))), "Tried it: saved = 3. Worked.");
        assert_eq!(test_in_words(&json!({}), None), "It will be tried once its downloads are in, after you say yes.");
        let bad = Ran { ok: false, error: "boom".into(), ..Default::default() };
        assert_eq!(test_in_words(&json!({ "n": 2 }), Some(&bad)), "Tried it on n = 2: it failed (boom).");
    }

    #[test]
    fn the_reviewer_is_the_review_slot_or_the_main_brain() {
        assert_eq!(review_model(&json!({ "models": { "bob": "a", "reviewer": "b" } })).as_deref(), Some("b"));
        assert_eq!(review_model(&json!({ "models": { "bob": "a", "reviewer": "b" }, "oneBrain": true })).as_deref(), Some("a"));
        assert_eq!(review_model(&json!({ "models": { "bob": "a" } })).as_deref(), Some("a"));
        assert_eq!(review_model(&json!({ "models": {} })), None);
    }
}
