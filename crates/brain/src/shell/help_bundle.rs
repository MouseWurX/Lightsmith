// Save a help bundle: one zip that lets another agent, or a person, work out what is wrong with this Lightsmith and get
// it running again (help-bundle.js). GET /api/help-bundle sends the zip's bytes; POST /api/help-bundle saves it in a
// folder the person picks (Lightsmith's window asks) and shows it there.
//
// What goes in: HANDOFF.md (read first), logbook.md (the last 3,000 lines), errors.md (every error and recovery
// line), settings.json (with nothing secret), facts.json (version, system, hardware, brains, queue), and the last three
// chats (40 messages each). Scrubbed first: the owner's names and user name, the home folder, the computer's name,
// passcodes, keys and tokens, and Tailscale addresses. Nothing is sent anywhere.
//
// The brain's own note (what it thinks is wrong) is added only when the chat brain is already loaded and idle, never
// in the Gaming session, and nothing is loaded for it. The engine is asked once its /health answers; the answer has no
// time limit, as every model call in Lightsmith.

use crate::js;
use crate::outside::Fetch as _;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const REPO: &str = "https://github.com/MouseWurX/Lightsmith";
pub const LOG_LINES: usize = 3000;
pub const CHATS: usize = 3;
pub const CHAT_MESSAGES: usize = 40;

/// secret-patterns.js SECRET_KEY: keys whose values never go out.
const SECRET_KEY: &str = r"(?i)pass(code|word)?|token|secret|api[-_]?key|\bkey$|credential|cookie|auth";
/// secret-patterns.js SECRET_VALUE: values that look like a key or token.
const SECRET_VALUE: &[&str] = &[
    r"\b\d{8,10}:[A-Za-z0-9_-]{30,}\b",
    r"\b[A-Za-z0-9_-]{24,28}\.[A-Za-z0-9_-]{6}\.[A-Za-z0-9_-]{27,40}\b",
    r"\bsk-[A-Za-z0-9_-]{16,}\b",
    r"\bhf_[A-Za-z0-9]{16,}\b",
    r"\bAIza[0-9A-Za-z_-]{30,}\b",
    r"\bgh[pousr]_[A-Za-z0-9]{30,}\b",
    r"\btskey-[A-Za-z0-9_-]{10,}\b",
    r"\b(?:Bearer|Basic)\s+[A-Za-z0-9+/=_.-]{16,}",
];
/// secret-patterns.js SECRET_ENV.
const SECRET_ENV: &[&str] = &["BOB_TELEGRAM_TOKEN", "BOB_DISCORD_TOKEN", "ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY", "OPENROUTER_API_KEY", "HF_TOKEN", "TAVILY_API_KEY", "BRAVE_API_KEY", "FIRECRAWL_API_KEY"];

/// help-bundle.js scrubber: takes the owner out of any text.
pub struct Scrub {
    secrets: Vec<String>,
    values: Vec<regex::Regex>,
    homes: Vec<String>,
    names: Vec<fancy_regex::Regex>,
    host: Option<fancy_regex::Regex>,
    ts_ip: regex::Regex,
    ts_host: regex::Regex,
}

impl Scrub {
    pub fn new(cfg: &Value, m: &crate::Machine) -> Scrub {
        let s = |v: Option<&Value>| js::string_or_empty(v).trim().to_string();
        let mut names: Vec<String> = Vec::new();
        for n in [s(cfg.get("callMe")), s(cfg.get("userName")), s(cfg.get("windowsName")), m.user_name.trim().to_string()] {
            if n.chars().count() >= 2 && !names.contains(&n) {
                names.push(n);
            }
        }
        let mut secrets = vec![s(cfg.pointer("/remote/passcode")), s(cfg.pointer("/telegram/token")), s(cfg.pointer("/discord/token"))];
        secrets.extend(cfg.pointer("/share/borrow/bobs").and_then(Value::as_array).into_iter().flatten().map(|b| s(b.get("passcode"))));
        secrets.extend(SECRET_ENV.iter().map(|k| m.env.get(*k).cloned().unwrap_or_default().trim().to_string()));
        secrets.retain(|x| x.chars().count() >= 4);
        let home = js::ps(&m.home_dir);
        let mut homes: Vec<String> = Vec::new();
        for h in [home.clone(), home.replace('\\', "/"), home.replace('/', "\\")] {
            if h.chars().count() > 3 && !homes.contains(&h) {
                homes.push(h);
            }
        }
        let word = |n: &str, extra: &str| fancy_regex::Regex::new(&format!(r"(?i)(?<![\w{extra}]){}(?![\w{extra}])", regex::escape(n))).ok();
        let host = m.env.get("COMPUTERNAME").or_else(|| m.env.get("HOSTNAME")).filter(|h| h.chars().count() >= 3).and_then(|h| word(h, "-"));
        Scrub {
            secrets,
            values: SECRET_VALUE.iter().filter_map(|r| regex::Regex::new(r).ok()).collect(),
            homes,
            names: names.iter().filter_map(|n| word(n, "")).collect(),
            host,
            ts_ip: regex::Regex::new(r"\b100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3}\b").unwrap(),
            ts_host: regex::Regex::new(r"(?i)\b[a-z0-9-]+\.[a-z0-9-]+\.ts\.net\b").unwrap(),
        }
    }

    pub fn text(&self, t: &str) -> String {
        let mut t = t.to_string();
        for s in &self.secrets {
            t = t.replace(s.as_str(), "[hidden]");
        }
        for re in &self.values {
            t = re.replace_all(&t, "[hidden]").into_owned();
        }
        for h in &self.homes {
            t = t.replace(h.as_str(), "<home>");
        }
        for n in &self.names {
            t = n.replace_all(&t, "the owner").into_owned();
        }
        if let Some(h) = &self.host {
            t = h.replace_all(&t, "this computer").into_owned();
        }
        t = self.ts_ip.replace_all(&t, "[tailscale address]").into_owned();
        self.ts_host.replace_all(&t, "[tailscale name]").into_owned()
    }

    /// help-bundle.js scrubObject: every secret-looking key dropped, every string scrubbed.
    pub fn object(&self, v: &Value, depth: usize) -> Value {
        if depth > 12 {
            return json!("[deep]");
        }
        let key = regex::Regex::new(SECRET_KEY).unwrap();
        match v {
            Value::Array(a) => Value::Array(a.iter().map(|x| self.object(x, depth + 1)).collect()),
            Value::Object(o) => {
                let mut out = Map::new();
                for (k, x) in o {
                    let empty = x.is_null() || x == "";
                    out.insert(k.clone(), if key.is_match(k) { if empty { x.clone() } else { json!("[hidden]") } } else { self.object(x, depth + 1) });
                }
                Value::Object(out)
            }
            Value::String(s) => json!(self.text(s)),
            _ => v.clone(),
        }
    }
}

fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn when(ms: f64) -> String {
    let iso = js::iso_time(ms);
    format!("{}Z", iso.replace('T', " ").chars().take(16).collect::<String>())
}

/// help-bundle.js errorLines: the lines that say something went wrong, or that something recovered.
pub fn error_lines(logbook: &str) -> Vec<String> {
    let kind = regex::Regex::new(r"^- .* \| (error|handoff|engine) \| ").unwrap();
    let words = regex::Regex::new(r"(?i)couldn't|failed|didn't|broke|dropped out|stopped as it started|not retrying").unwrap();
    logbook.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| kind.is_match(l) || words.is_match(l)).map(str::to_string).collect()
}

/// help-bundle.js recentChats: the newest chats, newest first.
fn recent_chats(b: &Brain) -> Vec<(String, f64)> {
    let dir = crate::chats::session_dir(b);
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut out: Vec<(String, f64)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let id = n.strip_suffix(".json")?;
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return None;
            }
            let t = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64;
            Some((id.to_string(), t))
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(CHATS);
    out
}

/// help-bundle.js chatReadout: who said what, when; tool calls and results in one line each.
pub fn chat_readout(msgs: &[Value], scrub: &Scrub) -> String {
    let cut = |s: &str, n: usize| js::slice(s, n);
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let rows: Vec<String> = msgs[msgs.len().saturating_sub(CHAT_MESSAGES)..]
        .iter()
        .filter_map(|m| {
            let at = m.get("at").and_then(Value::as_f64).map(|t| format!(" ({})", when(t))).unwrap_or_default();
            let content = js::string_or_empty(m.get("content"));
            match m.get("role").and_then(Value::as_str).unwrap_or("") {
                "user" => Some(format!("**The owner{at}:** {}", cut(&scrub.text(&crate::chats::said(m)), 2000))),
                "assistant" => {
                    let calls: Vec<String> = m.get("tool_calls").and_then(Value::as_array).into_iter().flatten().map(|c| format!("[called {}]", c.pointer("/function/name").or_else(|| c.get("name")).and_then(Value::as_str).unwrap_or("a tool"))).collect();
                    let parts: Vec<String> = [cut(&scrub.text(&content), 2000), calls.join(" ")].into_iter().filter(|p| !p.is_empty()).collect();
                    Some(format!("**Lightsmith{at}:** {}", parts.join(" ")))
                }
                "tool" => Some(format!("*tool result:* {}", cut(&flat(&scrub.text(&content)), 400))),
                "system" => Some(format!("*system note:* {}", cut(&flat(&scrub.text(&content)), 400))),
                _ => None,
            }
        })
        .collect();
    if rows.is_empty() {
        "(empty chat)".into()
    } else {
        rows.join("\n\n")
    }
}

/// help-bundle.js gatherFacts: everything the bundle knows without a brain.
pub fn gather_facts(b: &Brain, cfg: &Value, now: f64) -> Value {
    let m = &b.machine;
    let s = |k: &str| cfg.get(k).cloned().unwrap_or(Value::Null);
    let mut f = Map::new();
    f.insert("lightsmith".into(), json!({ "version": crate::status::VERSION, "build": super::update::build_commit(), "agentDir": s("agentDir"), "innDir": s("innDir"), "port": s("port"), "window": b.outside.window(&json!({ "do": "hello" })), "at": js::iso_time(now) }));
    f.insert("platform".into(), json!({ "os": m.platform, "arch": m.arch, "ramGB": m.total_mem.map(|t| (t as f64 / 1024f64.powi(3)).round()), "cpu": m.cpu_model }));
    f.insert("hardware".into(), crate::models::hardware(cfg, m));
    let desk = b.agent.get();
    let (model, _, _) = crate::status::model_for(cfg, "bob");
    f.insert("brain".into(), json!({ "busy": desk.is_some_and(|d| d.busy()), "session": crate::status::current_session(cfg), "loaded": desk.and_then(|d| d.link().current()).map(|(m, _)| m), "chatBrain": if model.is_empty() { Value::Null } else { json!(model) } }));
    f.insert("models".into(), cfg.get("models").cloned().unwrap_or(json!({})));
    let queue: Vec<Value> = desk.map(|d| d.queue_view()).and_then(|q| q.as_array().cloned()).unwrap_or_default();
    let queue: Vec<Value> = queue[queue.len().saturating_sub(20)..].iter().map(|j| json!({ "id": j["id"], "kind": j["kind"], "text": j["text"], "state": j["state"], "status": j["status"], "error": j["error"], "at": j["at"], "doneAt": j["doneAt"] })).collect();
    f.insert("queue".into(), json!(queue));
    f.insert("settingsNow".into(), json!(crate::agent::self_help::settings_now(cfg)));
    let agent = PathBuf::from(js::string_or_empty(cfg.get("agentDir")));
    f.insert("disk".into(), json!({ "freeGB": (m.disk_free)(&agent).map(|b| (b as f64 / 1e9).round()) }));
    Value::Object(f)
}

/// help-bundle.js brainNote: only from a chat brain already loaded and idle, never in Gaming. Ok(text, model) or
/// Err(why).
fn brain_note(b: &Brain, cfg: &Value, facts: &Value) -> Result<(String, String), String> {
    let Some(desk) = b.agent.get() else { return Err("no brain is running".into()) };
    if crate::status::current_session(cfg)["id"] == "light" {
        return Err("Gaming session: the brain is left alone".into());
    }
    if desk.busy() {
        return Err("Lightsmith is busy".into());
    }
    let (model, _, _) = crate::status::model_for(cfg, "bob");
    if model.is_empty() {
        return Err("no chat brain is set".into());
    }
    let link = desk.link();
    let Some((held, ctx)) = link.current() else { return Err(format!("the chat brain ({model}) isn't loaded, and nothing is loaded for this")) };
    if !(held == model || held.starts_with(&model) || model.starts_with(&held)) {
        return Err(format!("the chat brain ({model}) isn't loaded, and nothing is loaded for this"));
    }
    let base = format!("http://127.0.0.1:{}", link.port());
    let cut = crate::outside::Cut::new();
    let health = crate::outside::Plain.open("GET", &format!("{base}/health"), &[], &cut).map(|r| r.status);
    if health != Ok(200) {
        return Err("the engine didn't answer its health check".into());
    }
    let brief: String = js::slice(&serde_json::to_string_pretty(&json!({ "lightsmith": facts["lightsmith"], "platform": facts["platform"], "brain": facts["brain"], "errors": facts["errorTail"] })).unwrap_or_default(), 12000);
    let messages = [
        json!({ "role": "system", "content": "You are Lightsmith, writing a short diagnostic note about your own installation for another AI agent who will fix it. Plain sentences, no headings. Under 200 words. Do not invent facts; if the facts are not enough, say what to check first." }),
        json!({ "role": "user", "content": format!("Here are the facts about this installation, including recent error lines from the logbook:\n\n{brief}\n\nWrite: 1) what you think is wrong, 2) what the agent should check or try first, 3) anything that looks fine and can be skipped.") }),
    ];
    let one_slot = crate::agent::request::one_slot(cfg);
    let mut body = crate::agent::request::body(&crate::agent::request::Ask { model: &model, messages: &messages, tools: &[], loaded_ctx: ctx, think: crate::agent::request::Think::Off, coding: false, one_slot, lc: cfg.get("llamacpp"), presets: cfg.get("qwenPresets") }).map_err(|u| u.0)?;
    body["stream"] = json!(false);
    let bytes = body.to_string().into_bytes();
    let mut r = crate::outside::Plain.send_web("POST", &format!("{base}/v1/chat/completions"), &[("Content-Type".into(), "application/json".into())], &bytes, &cut).map_err(|e| format!("the engine didn't answer ({e})"))?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut r.body, &mut text).map_err(|e| format!("the engine's answer was cut off ({e})"))?;
    let v: Value = serde_json::from_str(&text).map_err(|_| "the engine's answer wasn't readable".to_string())?;
    let said = v.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("");
    let said = regex::Regex::new(r"(?s)<think>.*?</think>").unwrap().replace_all(said, "").trim().to_string();
    if said.is_empty() {
        Err("the brain answered with nothing".into())
    } else {
        Ok((said, model))
    }
}

/// help-bundle.js handoffText: the file an agent reads first. Already scrubbed by the caller.
fn handoff_text(f: &Value, note: &Result<(String, String), String>, errors: &[String], chats: &[String]) -> String {
    let l = &f["lightsmith"];
    let p = &f["platform"];
    let hw = &f["hardware"];
    let br = &f["brain"];
    let t = |v: &Value| match v {
        Value::Null => "unknown".to_string(),
        Value::String(s) => s.clone(),
        x => x.to_string(),
    };
    let models: Vec<String> = f["models"].as_object().into_iter().flatten().map(|(k, v)| format!("- {k}: {}", if js::truthy(Some(v)) { t(v) } else { "(none)".into() })).collect();
    let queue: Vec<String> = f["queue"].as_array().into_iter().flatten().filter(|j| j["state"] != "done").map(|j| {
        let err = if js::truthy(j.get("error")) { format!(" (error: {})", t(&j["error"])) } else { String::new() };
        format!("- {}: {}{err}", if js::truthy(j.get("status")) { t(&j["status"]) } else { t(&j["state"]) }, t(&j["text"]))
    }).collect();
    let gpu = if js::truthy(hw.get("gpu")) { format!("{}, about {} GB", t(&hw["gpu"]), t(&hw["vramGB"])) } else { "none detected".into() };
    let last: Vec<&String> = errors.iter().rev().take(15).collect::<Vec<_>>().into_iter().rev().collect();
    let now: Vec<String> = f["settingsNow"].as_str().unwrap_or("").lines().map(|l| format!("- {l}")).collect();
    let thinks = match note {
        Ok((text, model)) => format!("Written by Lightsmith's own brain ({model}) when the bundle was saved:\n\n{text}"),
        Err(why) => format!("The brain could not write its own note: {why}. This bundle was put together automatically instead, so assume the worst: the engine or the brain may not be working at all. Start with logbook.md and errors.md."),
    };
    format!(
        "# Help bundle from a Lightsmith installation

This zip was saved by the owner from Lightsmith's Settings (\"Save a help bundle\"). It is for an AI agent, or a person, who is helping the owner get Lightsmith working. Nothing in it was sent anywhere by Lightsmith; the owner chose to share it.

**Lightsmith** is a local AI assistant written in Rust. Its window (app/) talks to its brain (brain/), which runs language, picture, hearing and voice models on the owner's own computer through Lamplight, a llama.cpp-based engine. The code is public: {REPO}. Read the repository at the version below first, then this bundle, then help the owner.

## Where to start, agent
1. Read {REPO} at version {version} (build {build}). CODEMAP.md maps every folder; crates/brain/src/lib.rs lists every route; docs/handoffs/ holds the state of each piece of work.
2. Read errors.md (every error and recovery line, newest last) and the end of logbook.md. The logbook format is `- time | kind | what happened`.
3. Compare facts.json and settings.json with what the code expects for this system ({os}, {arch}).
4. Read chats/ to see what the owner was doing and what Lightsmith answered.
5. Tell the owner in plain steps what to click or change, using the names Settings shows.

## This Lightsmith
- Lightsmith {version} (build {build}), port {port}, window attached: {window}
- System: {os} ({arch}), processor {cpu}, RAM {ram} GB
- Graphics: {gpu}
- Free disk where Lightsmith keeps its models: {disk} GB
- Home folder: {agent}; data folder: {inn}
- Saved at {at}

## Brains (model per job slot)
{models}
- Busy when saved: {busy}; session: {session}
- Loaded in the engine when saved: {loaded}

## Unfinished or failed jobs
{queue}

## Last errors ({n_err} lines in errors.md)
{last}

## What is set right now
{now}

## What the brain itself thinks
{thinks}

## What is in this zip
- HANDOFF.md: this file
- errors.md: every error and recovery line from the logbook
- logbook.md: the last {LOG_LINES} lines of the logbook
- settings.json: the owner's settings, with every passcode, key and token removed
- facts.json: everything above as data
- chats/: the last {n_chats} chat{s} ({CHAT_MESSAGES} messages each){chat_list}

Scrubbed before saving: the owner's name and user name, the home folder, the computer's name, passcodes, API keys, bot tokens and Tailscale addresses. If something personal slipped through, it is a bug: please report it at {REPO}/issues.
",
        version = t(&l["version"]),
        build = if js::truthy(l.get("build")) { t(&l["build"]) } else { "unknown".into() },
        os = t(&p["os"]),
        arch = t(&p["arch"]),
        port = t(&l["port"]),
        window = if l["window"] == true { "yes" } else { "no" },
        cpu = if js::truthy(p.get("cpu")) { t(&p["cpu"]) } else { "unknown".into() },
        ram = t(&p["ramGB"]),
        disk = t(&f["disk"]["freeGB"]),
        agent = t(&l["agentDir"]),
        inn = t(&l["innDir"]),
        at = t(&l["at"]),
        models = if models.is_empty() { "- (no brains set)".into() } else { models.join("\n") },
        busy = if br["busy"] == true { "yes" } else { "no" },
        session = br["session"].get("label").or_else(|| br["session"].get("id")).map(t).unwrap_or_else(|| "unknown".into()),
        loaded = if js::truthy(br.get("loaded")) { t(&br["loaded"]) } else { "nothing".into() },
        queue = if queue.is_empty() { "- none".into() } else { queue.join("\n") },
        n_err = errors.len(),
        last = if last.is_empty() { "- none recorded".into() } else { last.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n") },
        now = if now.is_empty() { "- (not available)".into() } else { now.join("\n") },
        n_chats = chats.len(),
        s = if chats.len() == 1 { "" } else { "s" },
        chat_list = if chats.is_empty() { String::new() } else { format!(": {}", chats.join(", ")) },
    )
}

/// help-bundle.js bundleName.
pub fn bundle_name(now: f64) -> String {
    let iso = js::iso_time(now);
    let d: String = iso.chars().take(16).filter(|c| *c != '-' && *c != ':').collect();
    format!("lightsmith-help-bundle-{}.zip", d.replace('T', "-"))
}

/// What the bundle holds and how it came out.
pub struct Bundle {
    pub entries: Vec<(String, Vec<u8>)>,
    pub note: Result<(String, String), String>,
    pub chats: usize,
    pub errors: usize,
}

/// help-bundle.js buildBundle. `ask_brain`: whether the brain may add its note.
pub fn build(b: &Brain, cfg: &Value, now: f64, ask_brain: bool) -> Bundle {
    let scrub = Scrub::new(cfg, &b.machine);
    let mut facts = gather_facts(b, cfg, now);
    let logbook = std::fs::read(js::string_or_empty(cfg.get("logbook"))).map(|t| String::from_utf8_lossy(&t).into_owned()).unwrap_or_default();
    let errors: Vec<String> = error_lines(&logbook).iter().map(|l| scrub.text(l)).collect();
    facts["errorTail"] = json!(errors[errors.len().saturating_sub(30)..]);
    let note = if ask_brain { brain_note(b, cfg, &facts) } else { Err("not asked".into()) };
    let note = note.map(|(t, m)| (scrub.text(&t), m));
    facts.as_object_mut().map(|o| o.remove("errorTail"));
    let chats: Vec<(String, String)> = recent_chats(b)
        .into_iter()
        .map(|(id, t)| {
            let msgs = crate::chats::read_chat(b, &id).unwrap_or_default();
            (format!("chats/{id}.md"), format!("# Chat \"{id}\" (last {CHAT_MESSAGES} messages, saved {})\n\n{}\n", when(t), chat_readout(&msgs, &scrub)))
        })
        .collect();
    let mut settings = Map::new();
    for k in crate::config::setting_keys() {
        if let Some(v) = cfg.get(k) {
            settings.insert(k.clone(), v.clone());
        }
    }
    let settings = scrub.object(&Value::Object(settings), 0);
    let names: Vec<String> = chats.iter().map(|(n, _)| n.trim_start_matches("chats/").to_string()).collect();
    let mut files: Vec<(String, String)> = vec![
        ("HANDOFF.md".into(), scrub.text(&handoff_text(&facts, &note, &errors, &names))),
        ("errors.md".into(), format!("# Errors and recoveries from the logbook\n\n{}\n", if errors.is_empty() { "(none)".into() } else { errors.join("\n") })),
        ("logbook.md".into(), { let t = scrub.text(&tail(&logbook, LOG_LINES)); if t.is_empty() { "(no logbook yet)\n".into() } else { t } }),
        ("settings.json".into(), serde_json::to_string_pretty(&settings).unwrap_or_default()),
        ("facts.json".into(), scrub.text(&serde_json::to_string_pretty(&scrub.object(&facts, 0)).unwrap_or_default())),
    ];
    let n_chats = chats.len();
    files.extend(chats);
    let data = PathBuf::from(js::string_or_empty(cfg.get("dataDir")));
    if let Ok(t) = std::fs::read_to_string(data.join("loop-stats.json")) {
        files.push(("loop-stats.json".into(), t));
    }
    for tag in ["", "-beside"] {
        if let Ok(t) = std::fs::read(data.join(format!("llama-server{tag}-load-failed.txt"))) {
            files.push((format!("llama-server{tag}-load-failed.txt"), scrub.text(&tail(&String::from_utf8_lossy(&t), 2000))));
        }
    }
    Bundle { entries: files.into_iter().map(|(n, t)| (n, t.into_bytes())).collect(), note, chats: n_chats, errors: errors.len() }
}

/// GET /api/help-bundle: the zip's bytes (a phone saves it itself).
pub fn get_help_bundle(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let now = js::now_ms();
    let bundle = build(b, &cfg, now, true);
    let tmp = std::env::temp_dir().join(format!("lightsmith-help-{}-{}.zip", std::process::id(), now as i64));
    let r = crate::agent::security_files::write_zip_mem(&tmp, &bundle.entries).and_then(|_| std::fs::read(&tmp).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&tmp);
    match r {
        Ok(data) => {
            let who = if c.local { "this computer" } else { "a paired device" };
            crate::logbook::log(&cfg, "settings", &format!("help bundle sent to {who} ({})", if bundle.note.is_ok() { "with the brain's own note" } else { "automatic" }));
            let name = bundle_name(now);
            Reply::bytes_with_head(200, "application/zip", data, &[("content-disposition", &format!("attachment; filename=\"{name}\""))])
        }
        Err(e) => Reply::err(500, &e),
    }
}

/// POST /api/help-bundle { brain }: saved where the person picks (Lightsmith's own help-bundles folder when there is
/// no window to ask), then shown in its folder. Only on this computer.
pub fn post_help_bundle(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    let cfg = b.cfg();
    let picked = b.outside.window_ask(&json!({ "do": "pick", "folder": true, "title": "Save the help bundle in", "filters": [] }), std::time::Duration::from_secs(30 * 60));
    let folder = match &picked {
        Some(v) if js::string_or_empty(Some(v)).is_empty() => return Reply::ok(json!({ "ok": false, "cancelled": true })),
        Some(v) => PathBuf::from(js::string_or_empty(Some(v))),
        None => {
            let base = js::string_or_empty(cfg.get("painterDir"));
            let base = if base.is_empty() { js::string_or_empty(cfg.get("innDir")) } else { base };
            Path::new(&base).join("help-bundles")
        }
    };
    let ask_brain = c.body.as_ref().and_then(|v| v.get("brain")) != Some(&json!(false));
    let now = js::now_ms();
    let bundle = build(b, &cfg, now, ask_brain);
    let file = folder.join(bundle_name(now));
    let saved = std::fs::create_dir_all(&folder).map_err(|e| e.to_string()).and_then(|_| crate::agent::security_files::write_zip_mem(&file, &bundle.entries));
    if let Err(e) = saved {
        return Reply::ok(json!({ "ok": false, "why": e }));
    }
    let why = bundle.note.as_ref().err().cloned().unwrap_or_default();
    crate::logbook::log(&cfg, "settings", &format!("help bundle saved: {} ({})", bundle_name(now), if bundle.note.is_ok() { "with the brain's own note".to_string() } else { format!("automatic: {why}") }));
    let fs = js::ps(&file);
    let shown = b.outside.window(&json!({ "do": "reveal", "path": fs })) || super::open::system_open(b, &file, true);
    Reply::ok(json!({ "ok": true, "file": fs, "folder": js::ps(&folder), "brainNote": bundle.note.is_ok(), "why": why, "parts": bundle.entries.len(), "chats": bundle.chats, "errors": bundle.errors, "shown": shown, "pickedFolder": picked.is_some() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_is_taken_out_of_the_text() {
        let mut m = crate::Machine::test();
        m.user_name = "squeaky".into();
        m.home_dir = PathBuf::from("/home/squeaky");
        m.env.insert("HF_TOKEN".into(), "abcd1234secret".into());
        m.env.insert("HOSTNAME".into(), "npc-box".into());
        let cfg = json!({ "callMe": "Sam", "remote": { "passcode": "424242" } });
        let s = Scrub::new(&cfg, &m);
        let t = s.text("Sam saved /home/squeaky/x.txt on npc-box with 424242, abcd1234secret, hf_ABCDEFGHIJKLMNOPQRST and 100.101.2.3 (box.tail1.ts.net). Samuel stays.");
        assert_eq!(t, "the owner saved <home>/x.txt on this computer with [hidden], [hidden], [hidden] and [tailscale address] ([tailscale name]). Samuel stays.");
        let o = s.object(&json!({ "apiKey": "x", "token": "", "name": "Sam", "list": [{ "passcode": 1 }] }), 0);
        assert_eq!(o, json!({ "apiKey": "[hidden]", "token": "", "name": "the owner", "list": [{ "passcode": "[hidden]" }] }));
    }

    #[test]
    fn only_trouble_lines_are_errors() {
        let log = "- 10:00 | chat | hello\n- 10:01 | engine | started\n- 10:02 | model | couldn't wake x\r\n- 10:03 | error | boom";
        assert_eq!(error_lines(log), vec!["- 10:01 | engine | started", "- 10:02 | model | couldn't wake x", "- 10:03 | error | boom"]);
    }

    #[test]
    fn bundle_names_carry_the_time() {
        assert_eq!(bundle_name(1_766_300_000_000.0), "lightsmith-help-bundle-20251221-0653.zip");
    }
}
