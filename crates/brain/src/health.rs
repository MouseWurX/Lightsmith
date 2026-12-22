// The Health panel (Settings, Advanced, Health): GET /api/health reads how each part of the app is, and
// POST /api/health { fix } runs one of the fixes it offers. Bob's health.js and harness-routes.js, in Lightsmith's own
// wording (the app speaks as software, in second person). The panel only looks; nothing changes until a fix is pressed.
//   engine   the engine answers
//   brain    which models are loaded (none is fine: the chat model loads when you send a message)
//   card     graphics memory in use (NVIDIA cards, read with nvidia-smi)
//   disk     free space on the drive that holds the home folder
//   mesh     paired devices on the Mesh, how many answer
//   errors   the last errors in the log
//   crashes  saved crash reports
// Bob's weekly reliability line and per-tool error counts come from counters the Rust brain doesn't keep yet, so
// those two checks are left out rather than shown empty.
//
// A fix is { id, label }: a server fix ("wake", "free-card") or a place in the app ("go:section:<id>" opens a Settings
// section, "go:action.<key>" runs a Settings action; crates/ui/src/panels.rs Health, crates/pages/settings panel_drain).

use crate::{js, Brain, Call, Reply};
use serde_json::{json, Value};
use std::time::Duration;

pub const DISK_WARN_GB: f64 = 10.0;
pub const DISK_BAD_GB: f64 = 2.0;
pub const CARD_WARN: f64 = 0.92;
pub const SERVER_FIXES: [&str; 2] = ["wake", "free-card"];

/// The graphics card as nvidia-smi reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub name: String,
    pub used_gb: f64,
    pub total_gb: f64,
}

/// Plain facts the checks are made from. `None` reads as "can't tell".
#[derive(Debug, Clone, Default)]
pub struct Probes {
    pub engine_ok: bool,
    pub engine_name: String,
    pub models: Vec<String>,
    pub chat_model: String,
    pub chat_model_name: String,
    pub card: Option<Card>,
    pub disk_free_gb: Option<f64>,
    /// Paired devices: (name, answers).
    pub peers: Vec<(String, bool)>,
    pub log_text: String,
    pub crashes: usize,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The last `n` error lines of the log (" | error | " lines), each cut to 220 characters.
pub fn error_lines(log: &str, n: usize) -> Vec<String> {
    let lines: Vec<&str> = log.lines().filter(|l| l.contains(" | error | ")).collect();
    lines[lines.len().saturating_sub(n)..].iter().map(|l| js::slice(l.strip_prefix("- ").unwrap_or(l), 220)).collect()
}

/// health.js healthChecks: one line per part, and the worst level among them.
pub fn checks(p: &Probes) -> Value {
    let mut out: Vec<Value> = Vec::new();
    let engine = if p.engine_name.is_empty() { "The engine".to_string() } else { p.engine_name.clone() };
    out.push(if p.engine_ok {
        json!({ "id": "engine", "label": "Engine", "level": "ok", "says": format!("{engine} answers.") })
    } else {
        json!({ "id": "engine", "label": "Engine", "level": "bad", "says": format!("{engine} doesn't answer."), "fix": { "id": "go:section:models", "label": "Open Models settings" } })
    });
    out.push(if !p.models.is_empty() {
        json!({ "id": "brain", "label": "Model", "level": "ok", "says": format!("Loaded: {}.", p.models.join(", ")) })
    } else if !p.chat_model.is_empty() {
        let name = if p.chat_model_name.is_empty() { &p.chat_model } else { &p.chat_model_name };
        json!({ "id": "brain", "label": "Model", "level": "info", "says": format!("No model is loaded. {name} loads when you send a message."), "fix": { "id": "wake", "label": "Load it now" } })
    } else {
        json!({ "id": "brain", "label": "Model", "level": "info", "says": "No chat model is chosen yet.", "fix": { "id": "go:section:models", "label": "Choose a model" } })
    });
    match &p.card {
        Some(c) if c.total_gb > 0.0 => {
            let high = c.used_gb / c.total_gb >= CARD_WARN;
            let on = if c.name.is_empty() { String::new() } else { format!(" on the {}", c.name) };
            let mut v = json!({ "id": "card", "label": "Graphics memory", "level": if high { "warn" } else { "ok" }, "says": format!("{} of {} GB in use{on}.{}", js::num(c.used_gb), js::num(c.total_gb), if high { " A model may not fit, or may run slowly." } else { "" }) });
            if high {
                v["fix"] = json!({ "id": "free-card", "label": "Unload models" });
            }
            out.push(v);
        }
        _ => out.push(json!({ "id": "card", "label": "Graphics memory", "level": "info", "says": "Graphics memory can't be read on this computer (it is read on NVIDIA cards only)." })),
    }
    match p.disk_free_gb {
        Some(gb) => {
            let level = if gb < DISK_BAD_GB { "bad" } else if gb < DISK_WARN_GB { "warn" } else { "ok" };
            let mut v = json!({ "id": "disk", "label": "Disk space", "level": level, "says": format!("{} GB free on the drive that holds your home folder.{}", js::num(gb), if level != "ok" { " Downloads and saves may fail." } else { "" }) });
            if level != "ok" {
                v["fix"] = json!({ "id": "go:section:data", "label": "Open Data and privacy" });
            }
            out.push(v);
        }
        None => out.push(json!({ "id": "disk", "label": "Disk space", "level": "info", "says": "The free space couldn't be read." })),
    }
    if p.peers.is_empty() {
        out.push(json!({ "id": "mesh", "label": "Mesh", "level": "info", "says": "No other devices are paired." }));
    } else {
        let up = p.peers.iter().filter(|x| x.1).count();
        let down: Vec<&str> = p.peers.iter().filter(|x| !x.1).map(|x| x.0.as_str()).collect();
        let mut v = json!({ "id": "mesh", "label": "Mesh", "level": if down.is_empty() { "ok" } else { "warn" }, "says": format!("{up} of {} answer.{}", plural(p.peers.len(), "paired device", "paired devices"), if down.is_empty() { String::new() } else { format!(" Not answering: {}.", down.join(", ")) }) });
        if !down.is_empty() {
            v["fix"] = json!({ "id": "go:section:devices", "label": "Open Devices" });
        }
        out.push(v);
    }
    let errs = error_lines(&p.log_text, 5);
    out.push(if errs.is_empty() {
        json!({ "id": "errors", "label": "Last errors", "level": "ok", "says": "No errors in the log." })
    } else {
        json!({ "id": "errors", "label": "Last errors", "level": "info", "says": if errs.len() == 1 { "The last error in the log:".to_string() } else { format!("The last {} errors in the log:", errs.len()) }, "lines": errs, "fix": { "id": "go:action.helpBundle", "label": "Save a help bundle" } })
    });
    if p.crashes > 0 {
        out.push(json!({ "id": "crashes", "label": "Crash reports", "level": "warn", "says": format!("{} saved.", plural(p.crashes, "crash report", "crash reports")), "fix": { "id": "go:action.helpBundle", "label": "Save a help bundle" } }));
    }
    let worst = if out.iter().any(|c| c["level"] == "bad") { "bad" } else if out.iter().any(|c| c["level"] == "warn") { "warn" } else { "ok" };
    json!({ "checks": out, "worst": worst })
}

/// nvidia-smi's first card: name, used and total memory in GB (one decimal).
pub fn parse_card(text: &str) -> Option<Card> {
    let first = text.lines().next()?.trim();
    let f: Vec<&str> = first.split(',').map(str::trim).collect();
    let (name, used, total) = (f.first()?, f.get(1)?.parse::<f64>().ok()?, f.get(2)?.parse::<f64>().ok()?);
    if name.is_empty() {
        return None;
    }
    let gb = |mib: f64| (mib / 102.4).round() / 10.0;
    Some(Card { name: name.to_string(), used_gb: gb(used), total_gb: gb(total) })
}

/// A paired device answers when its address takes a connection within 2.5 seconds.
fn answers(address: &str) -> bool {
    use std::net::ToSocketAddrs;
    let a = address.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
    let Ok(mut addrs) = a.to_socket_addrs() else { return false };
    addrs.next().is_some_and(|s| std::net::TcpStream::connect_timeout(&s, Duration::from_millis(2500)).is_ok())
}

/// server.js healthProbes, from the brain's own state.
fn probes(b: &Brain) -> Probes {
    let cfg = b.cfg();
    let st = crate::status::status(b, &Call::default()).body;
    let chat = js::string(st.get("models").and_then(|m| m.get("bob")));
    let models: Vec<String> = st["loaded"].as_array().into_iter().flatten().filter_map(|m| m.get("name").and_then(Value::as_str).or_else(|| m.as_str())).filter(|s| !s.is_empty()).map(String::from).collect();
    let card = b.outside.run("nvidia-smi", &["--query-gpu=name,memory.used,memory.total".into(), "--format=csv,noheader,nounits".into()], Duration::from_secs(4)).and_then(|t| parse_card(&t));
    let disk_free_gb = crate::host::disk_free(&b.home.agent_dir).map(|bytes| (bytes as f64 / 1e8).round() / 10.0);
    let home = || crate::mesh::home_ips(b);
    let bobs: Vec<Value> = cfg.pointer("/share/borrow/bobs").and_then(Value::as_array).cloned().unwrap_or_default();
    let peers: Vec<(String, bool)> = std::thread::scope(|s| {
        let hs: Vec<_> = bobs
            .iter()
            .filter_map(|x| {
                let a = js::string(x.get("address"));
                crate::mesh::clean_bob_address(&cfg, &a, &home).map(|clean| {
                    let name = Some(js::string(x.get("name"))).filter(|n| !n.is_empty()).unwrap_or_else(|| clean.clone());
                    s.spawn(move || (name, answers(&clean)))
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let log_text = crate::logbook::book(&cfg).and_then(|f| std::fs::read_to_string(f).ok()).map(|t| t.chars().rev().take(20000).collect::<Vec<_>>().into_iter().rev().collect()).unwrap_or_default();
    let crashes = crate::harness_routes::list_reports(&cfg).iter().filter(|r| r["seen"] != true).count();
    Probes {
        engine_ok: st["ollama"] != false,
        engine_name: js::string(st.get("engine")),
        models,
        chat_model_name: if chat.is_empty() { String::new() } else { crate::catalog::friendly_name(&crate::catalog::current(&cfg), &chat) },
        chat_model: chat,
        card,
        disk_free_gb,
        peers,
        log_text,
        crashes,
    }
}

/// GET /api/health
pub fn get_health(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(checks(&probes(b)))
}

/// POST /api/health { fix }: "wake" loads the chat model now; "free-card" unloads every model (not while a job runs).
/// Only on this computer.
pub fn post_health(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Health fixes can only be run on this computer.");
    }
    let fix = js::string(c.body.as_ref().and_then(|v| v.get("fix")));
    if !SERVER_FIXES.contains(&fix.as_str()) {
        return Reply::err(400, "That fix isn't known.");
    }
    if let Some(d) = b.agent.get() {
        if fix == "free-card" && d.working_now() {
            return Reply::err(409, "A job is running. Let it finish, or press Stop, then try again.");
        }
    }
    if fix == "wake" {
        b.desk().wake_for_typing();
    } else {
        b.engine.main.stop();
        if let Some(d) = b.agent.get() {
            d.broadcast(json!({ "type": "brain" }));
        }
    }
    crate::logbook::log(&b.cfg(), "settings", &format!("health: {fix} (your click)"));
    let mut v = checks(&probes(b));
    v["ok"] = json!(true);
    Reply::ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fine() -> Probes {
        Probes { engine_ok: true, engine_name: "Lamplight".into(), models: vec!["Qwen 4".into()], card: Some(Card { name: "RTX 5090".into(), used_gb: 10.0, total_gb: 32.0 }), disk_free_gb: Some(120.5), ..Probes::default() }
    }

    fn check<'a>(v: &'a Value, id: &str) -> &'a Value {
        v["checks"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("no {id} check"))
    }

    #[test]
    fn a_healthy_computer_reads_ok_everywhere() {
        let v = checks(&fine());
        assert_eq!(v["worst"], "ok");
        assert_eq!(check(&v, "engine")["says"], "Lamplight answers.");
        assert_eq!(check(&v, "brain")["says"], "Loaded: Qwen 4.");
        assert_eq!(check(&v, "card")["says"], "10 of 32 GB in use on the RTX 5090.");
        assert_eq!(check(&v, "disk")["says"], "120.5 GB free on the drive that holds your home folder.");
        assert_eq!(check(&v, "mesh")["says"], "No other devices are paired.");
        assert_eq!(check(&v, "errors")["level"], "ok");
        assert!(v["checks"].as_array().unwrap().iter().all(|c| c["id"] != "crashes"));
    }

    #[test]
    fn each_problem_offers_its_fix() {
        let p = Probes {
            engine_ok: false,
            chat_model: "qwen4-35b-a3b".into(),
            chat_model_name: "Qwen 4 35B".into(),
            card: Some(Card { name: String::new(), used_gb: 30.0, total_gb: 32.0 }),
            disk_free_gb: Some(1.5),
            peers: vec![("Laptop".into(), true), ("Den".into(), false)],
            log_text: "# log\n- 12-21 | chat | fine\n- 12-21 10:00 | error | engine stopped\n".into(),
            crashes: 2,
            ..Probes::default()
        };
        let v = checks(&p);
        assert_eq!(v["worst"], "bad");
        assert_eq!(check(&v, "engine")["says"], "The engine doesn't answer.");
        assert_eq!(check(&v, "engine")["fix"]["id"], "go:section:models");
        assert_eq!(check(&v, "brain")["says"], "No model is loaded. Qwen 4 35B loads when you send a message.");
        assert_eq!(check(&v, "brain")["fix"]["id"], "wake");
        assert_eq!(check(&v, "card")["fix"]["id"], "free-card");
        assert_eq!(check(&v, "disk")["level"], "bad");
        assert_eq!(check(&v, "mesh")["says"], "1 of 2 paired devices answer. Not answering: Den.");
        assert_eq!(check(&v, "errors")["lines"], json!(["12-21 10:00 | error | engine stopped"]));
        assert_eq!(check(&v, "errors")["says"], "The last error in the log:");
        assert_eq!(check(&v, "crashes")["says"], "2 crash reports saved.");
        let no_pick = checks(&Probes { engine_ok: true, ..Probes::default() });
        assert_eq!(check(&no_pick, "brain")["fix"]["id"], "go:section:models");
        assert_eq!(check(&no_pick, "card")["level"], "info");
        assert_eq!(check(&no_pick, "disk")["level"], "info");
    }

    #[test]
    fn nvidia_smi_reads_as_gigabytes() {
        assert_eq!(parse_card("NVIDIA GeForce RTX 5090, 10240, 32607\n"), Some(Card { name: "NVIDIA GeForce RTX 5090".into(), used_gb: 10.0, total_gb: 31.8 }));
        assert_eq!(parse_card(""), None);
        assert_eq!(parse_card("No devices were found"), None);
    }

    #[test]
    fn only_the_last_five_errors_are_shown() {
        let log: String = (1..=8).map(|i| format!("- t | error | problem {i}\n")).collect();
        let e = error_lines(&log, 5);
        assert_eq!(e.len(), 5);
        assert_eq!(e[0], "t | error | problem 4");
    }
}
