// The model's own trained add-on (one LoRA file) that the Models project's repair loop found clearly better: used by itself in
// new chats, with one step back (owner, Dec 28, 2026: "start using it if its a clear win without asking").
//
// <home>/improve/checkpoints/active.json, written by that loop, names it: { model, active: { n, lora, sha256 }, before }.
// `n` counts the checkpoints; 0 is what the model started with, whose `lora` may be null (none). Each file holds every kept fix
// before it, so one is loaded and never a stack.
//
// lora.json beside it is ours: { model, use, before, undone, problem, seen, used }. `use` is what the engine loads. It moves
// only in `renew`, called when a new chat starts, and in `post_lora`, the page's button. A chat picked up later runs on it
// too: the engine starts again and reads that chat afresh, so nothing read with another add-on is reused.
//
// An undo is written in `undone` (fingerprints). The repair loop is meant to read it there and go back too before its next round,
// since its own index would build on what was undone.
//
// An add-on picked by hand for the model (lab_fit.rs, Fit a big model) wins, and the page says so.

use crate::{improve, improve_history, js, Brain, Call, Home, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const FILE: &str = "lora.json";

/// The model's file name: what active.json and our notes are matched by.
fn name(f: &str) -> String {
    crate::lab_plans::basename(f).to_lowercase()
}
fn file_of(cfg: &Value, model: &str) -> String {
    crate::engine::args::resolve(cfg, model).map(|f| name(&f.gguf.to_string_lossy())).unwrap_or_default()
}
fn state(cfg: &Value) -> Value {
    let agent = js::string_or_empty(cfg.get("agentDir"));
    if agent.is_empty() { Value::Null } else { js::read_json(&Path::new(&agent).join("improve").join(FILE)).unwrap_or(Value::Null) }
}
/// Which checkpoint two entries name: its fingerprint, null for none.
fn same(a: &Value, b: &Value) -> bool {
    a["sha256"] == b["sha256"]
}
fn stamp(f: &Path) -> Value {
    let Ok(m) = std::fs::metadata(f) else { return Value::Null };
    let at = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
    json!([js::ps(f), m.len(), at])
}

/// Why a checkpoint can't be loaded, or None. A file already checked is read again only once it has changed.
fn fault(c: &Value, seen: &mut Value) -> Option<String> {
    let Some(lora) = c["lora"].as_str() else {
        return None;
    };
    let f = Path::new(lora);
    let is = stamp(f);
    if is.is_null() {
        return Some("its file is missing".into());
    }
    if lora.contains(',') {
        return Some("the engine can't load it from a folder with a comma in its name".into());
    }
    let sum = c["sha256"].as_str().unwrap_or("").to_lowercase();
    if !sum.is_empty() && seen[&sum] == is {
        return None;
    }
    match crate::hash::sha256_file(f) {
        Ok(s) if s == sum => {
            seen[&sum] = is;
            None
        }
        Ok(_) => Some("its file isn't the one that was tested (the checksum differs)".into()),
        Err(e) => Some(format!("its file can't be read: {e}")),
    }
}

/// An entry of active.json with its file's whole path.
fn entry(home: &Home, v: &Value) -> Value {
    let lora = v["lora"].as_str().filter(|l| !l.is_empty()).map(|l| js::ps(&improve::dir(home).join("checkpoints").join(l)));
    json!({ "n": v["n"], "sha256": if lora.is_some() { v["sha256"].clone() } else { Value::Null }, "lora": lora })
}

/// A new chat starts: the checkpoint found best goes into use. When its file is missing or isn't the one that was tested, the
/// last good one stays, and the page says so.
pub fn renew(home: &Home, cfg: &Value) {
    let model = file_of(cfg, &improve::model(cfg));
    let active = js::read_json(&improve::dir(home).join("checkpoints/active.json")).unwrap_or(Value::Null);
    if model.is_empty() || (active.is_null() && !improve::dir(home).join(FILE).is_file()) {
        return;
    }
    let moved = crate::saving::one_writer(&improve::dir(home).join(FILE), || {
        let old = improve::read(home, FILE);
        let new = settle(home, &model, &active, &old);
        if new != old {
            if !same(&new["use"], &old["use"]) || new["problem"] != old["problem"] {
                crate::logbook::log(cfg, "engine", &format!("{model}: {}", says(&new)));
            }
            if improve::write(home, FILE, &new).is_ok() && !same(&new["use"], &old["use"]) {
                let was = if old["use"].is_null() { new["before"].clone() } else { old["use"].clone() };
                return Some((was, new));
            }
        }
        None
    });
    if let Some((old, new)) = moved {
        notice(home, &old, &new, false);
    }
}

fn called(c: &Value) -> String {
    if c["lora"].is_string() { format!("Checkpoint {}", c["n"]) } else { "The plain model".into() }
}

/// The line in the model's history. What was fixed and how the test went come from the repair loop's record of the checkpoint.
fn notice(home: &Home, old: &Value, new: &Value, by_you: bool) {
    let is = &new["use"];
    let (from, to) = (old["n"].as_i64().unwrap_or(0), is["n"].as_i64().unwrap_or(0));
    let back = by_you || to < from || !is["lora"].is_string();
    let problem = new["problem"].as_str().unwrap_or("");
    let name = called(is);
    let r = if back { Value::Null } else { js::read_json(&improve::dir(home).join(format!("checkpoints/{to:03}/record.json"))).unwrap_or(Value::Null) };
    let said = |k: &str| r[k].as_str().unwrap_or("").to_string();
    let why = if by_you { "You undid it.".into() } else if back && !problem.is_empty() { problem.to_string() } else if back { "The repair loop went back to it.".into() } else { "It passed the rules for a clear win on questions it had never seen.".to_string() };
    let line = if back { format!("Self-improvement took a trained add-on back. {name} is in use.") } else { format!("Self-improvement put a better trained add-on in use: {}.", name.to_lowercase()) };
    let change = if back { format!("{name} is in use again.") } else if said("fix").is_empty() { "A new trained add-on is loaded with the model.".into() } else { format!("A new trained add-on is loaded with the model. The fix: {}.", said("fix")) };
    improve_history::add(home, json!({ "kind": if back { "back" } else { "live" }, "title": format!("Trained add-on: {}", name.to_lowercase()), "change": change, "why": why, "better": said("why"), "leaned": "", "replaced": called(old), "lora": is["sha256"], "told": by_you, "line": format!("{line} See or undo it in the Lab, Self-improvement.") }));
}

fn settle(home: &Home, model: &str, active: &Value, old: &Value) -> Value {
    let ours = old["model"] == json!(model);
    let wanted = active["model"].as_str().is_some_and(|m| name(m) == model) && active["active"].is_object();
    if !ours && !wanted {
        return old.clone();
    }
    let mut s = if ours { old.clone() } else { json!({ "model": model, "use": null, "before": null, "undone": [], "seen": {}, "used": old["used"] }) };
    let mut seen = s["seen"].take();
    let mut problem = String::new();
    if wanted {
        let a = entry(home, &active["active"]);
        let undone = s["undone"].as_array().is_some_and(|l| l.contains(&a["sha256"]));
        if !undone {
            match fault(&a, &mut seen) {
                Some(why) => problem = format!("Checkpoint {} was found better but isn't used: {why}.", a["n"]),
                None if ours && same(&a, &s["use"]) => {
                    s["use"] = a;
                    s["before"] = entry(home, &active["before"]);
                    s["undone"] = json!([]);
                }
                None => {
                    s["before"] = if ours { s["use"].take() } else { entry(home, &active["before"]) };
                    s["use"] = a;
                    s["undone"] = json!([]);
                }
            }
        }
    } else {
        problem = "The list of checkpoints (active.json) is missing or is for another model, so the last good one stays in use.".into();
    }
    // The one in use can go missing too: one step back, then the plain model.
    if let Some(why) = fault(&s["use"], &mut seen) {
        problem = format!("Checkpoint {} can't be used any more: {why}.", s["use"]["n"]);
        s["use"] = if fault(&s["before"], &mut seen).is_none() { s["before"].take() } else { Value::Null };
        s["before"] = Value::Null;
    }
    if let Some(f) = s["use"]["lora"].as_str().map(str::to_string) {
        let mut used = s["used"].as_array().cloned().unwrap_or_default();
        if !used.contains(&json!(f)) {
            used.push(json!(f));
        }
        s["used"] = json!(used);
    }
    s["seen"] = seen;
    s["problem"] = json!(problem);
    s
}

fn says(s: &Value) -> String {
    let now = match s["use"]["lora"].as_str() {
        Some(_) => format!("Checkpoint {} is in use: the trained add-on that was found clearly better.", s["use"]["n"]),
        None => "The plain model is in use, with no trained add-on.".into(),
    };
    format!("{now} {}", s["problem"].as_str().unwrap_or("")).trim().to_string()
}

/// The add-on `model` loads with, if it has one in use and its file is there. One picked by hand is lab_fit.rs's to load.
pub fn file(cfg: &Value, model: &str) -> Option<String> {
    let s = state(cfg);
    let f = s["use"]["lora"].as_str().filter(|f| Path::new(f).is_file())?;
    (s["model"] == json!(file_of(cfg, model))).then(|| f.to_string())
}

/// What the results of a model are kept under, beside its file: the add-on's fingerprint. Another one counts as a changed model.
pub fn id(cfg: &Value) -> String {
    let model = improve::model(cfg);
    let sha = file(cfg, &model).filter(|_| crate::lab_fit::adapter(cfg, &model).is_none()).and_then(|_| state(cfg)["use"]["sha256"].as_str().map(|s| s.chars().take(16).collect::<String>()));
    sha.map_or(String::new(), |s| format!(" lora {s}"))
}

/// Whether a model loaded with `args` has the add-on that is in use now. False: it loads again before the next message. An
/// add-on we never loaded was put there by hand and stays.
pub fn load_fits(cfg: &Value, model: &str, args: &[String]) -> bool {
    let s = state(cfg);
    if s.is_null() || crate::lab_fit::adapter(cfg, model).is_some() {
        return true;
    }
    let have = args.iter().position(|a| a.starts_with("--lora")).and_then(|i| args.get(i + 1));
    if have.is_some_and(|h| !s["used"].as_array().is_some_and(|l| l.contains(&json!(h)))) {
        return true;
    }
    file(cfg, model).as_ref() == have
}

/// For the page: { says, back, again }, or null when the model has never had one.
pub fn view(cfg: &Value) -> Value {
    let (s, model) = (state(cfg), improve::model(cfg));
    if s.is_null() || s["model"] != json!(file_of(cfg, &model)) {
        return Value::Null;
    }
    let by_hand = crate::lab_fit::adapter(cfg, &model).is_some();
    let says = if by_hand { "The add-on you picked in Fit a big model is in use, so a checkpoint isn't.".to_string() } else { says(&s) };
    let undone = s["undone"].as_array().is_some_and(|l| !l.is_empty());
    json!({ "says": says, "sha256": s["use"]["sha256"], "back": !by_hand && !undone && s["use"]["lora"].is_string(), "again": !by_hand && undone })
}

/// POST /api/improve/lora { back: true }: the checkpoint before the one in use. { back: false }: the best one again. It counts
/// from the next message, which loads the model again.
pub fn post_lora(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only this computer can change the model.");
    }
    let Some(back) = c.body.as_ref().and_then(|v| v["back"].as_bool()) else { return Reply::ok(json!({ "ok": false, "why": "Say back true or false." })) };
    let f: PathBuf = improve::dir(&b.home).join(FILE);
    let r = crate::saving::one_writer(&f, || {
        let mut s = improve::read(&b.home, FILE);
        let old = s["use"].clone();
        if back {
            if !s["use"]["lora"].is_string() {
                return Err("No trained add-on is in use.".to_string());
            }
            let gone = s["use"]["sha256"].clone();
            s["use"] = s["before"].take();
            s["undone"] = json!([gone]);
        } else {
            s["undone"] = json!([]);
        }
        s["problem"] = json!("");
        improve::write(&b.home, FILE, &s).map(|_| (old, s))
    });
    match r {
        Ok((old, s)) => {
            if back {
                notice(&b.home, &old, &s, true);
            }
            renew(&b.home, &b.cfg());
            Reply::ok(json!({ "ok": true }))
        }
        Err(e) => Reply::ok(json!({ "ok": false, "why": e })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(h: &Home) -> Value {
        json!({ "agentDir": js::ps(&h.agent_dir), "models": { "bob": "m" }, "llamacpp": { "models": { "m": { "gguf": js::ps(&h.agent_dir.join("M-Q4.gguf")) }, "other": { "gguf": "other.gguf" } } } })
    }
    /// Checkpoint `n` as the repair loop writes it: a folder of its own.
    fn made(h: &Home, n: u64) -> Value {
        let d = improve::dir(h).join(format!("checkpoints/{n}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("lora.gguf"), format!("weights {n}")).unwrap();
        json!({ "n": n, "lora": format!("{n}/lora.gguf"), "sha256": crate::hash::sha256_hex(format!("weights {n}").as_bytes()) })
    }
    fn say(h: &Home, active: &Value, before: &Value) {
        improve::write(h, "checkpoints/active.json", &json!({ "model": "/else/where/m-q4.gguf", "active": active, "before": before })).unwrap();
    }

    #[test]
    fn the_best_checkpoint_is_loaded_and_the_last_good_one_kept_when_its_file_is_wrong() {
        let h = improve::tests::home("lora");
        let c = cfg(&h);
        let n = |c: &Value| state(c)["use"]["n"].clone();
        renew(&h, &c);
        assert!(state(&c).is_null() && file(&c, "m").is_none() && view(&c).is_null() && load_fits(&c, "m", &[]));

        let none = json!({ "n": 0, "lora": null, "sha256": null });
        let (one, two) = (made(&h, 1), made(&h, 2));
        // None at all is a normal state, and no news.
        say(&h, &none, &Value::Null);
        renew(&h, &c);
        assert!(file(&c, "m").is_none() && load_fits(&c, "m", &[]) && improve_history::list(&h).is_empty() && view(&c)["says"] == "The plain model is in use, with no trained add-on.");
        say(&h, &one, &none);
        assert!(file(&c, "m").is_none(), "a chat that is open keeps what it has");
        let plain = improve::model_id(&c);
        renew(&h, &c);
        let f1 = file(&c, "m").unwrap();
        assert!(f1.ends_with("lora.gguf") && file(&c, "other").is_none() && improve::model_id(&c) != plain);
        let args = |f: &str| vec!["-m".to_string(), "x".into(), "--lora".into(), f.to_string()];
        assert!(!load_fits(&c, "m", &[]) && load_fits(&c, "m", &args(&f1)) && load_fits(&c, "m", &args("/by/hand.gguf")));
        // The engine's command line gets it, once.
        assert_eq!(crate::lab_fit::launch(&c, "m", &[], false).0, args(&f1)[2..]);
        assert!(crate::lab_fit::launch(&c, "m", &args("/by/hand.gguf"), false).0.is_empty());

        // The next one's file was changed after its test: the last good one stays, and it is said.
        say(&h, &two, &one);
        let f2 = improve::dir(&h).join("checkpoints/2/lora.gguf");
        std::fs::write(&f2, "other weights").unwrap();
        renew(&h, &c);
        assert_eq!(n(&c), 1);
        assert!(view(&c)["says"].as_str().unwrap().contains("checksum differs"), "{}", view(&c));
        std::fs::write(&f2, "weights 2").unwrap();
        renew(&h, &c);
        assert_eq!((n(&c), &view(&c)["says"]), (json!(2), &json!("Checkpoint 2 is in use: the trained add-on that was found clearly better.")));
        assert!(!load_fits(&c, "m", &args(&f1)), "loaded again before the next message");
        // Its file goes missing, and the list with it: one step back.
        std::fs::remove_file(&f2).unwrap();
        std::fs::remove_file(improve::dir(&h).join("checkpoints/active.json")).unwrap();
        renew(&h, &c);
        assert_eq!(n(&c), 1);
        let _ = std::fs::remove_dir_all(&h.agent_dir);
    }

    #[test]
    fn one_step_back_holds_until_a_newer_one_is_best() {
        let h = improve::tests::home("lora-back");
        std::fs::write(&h.config_file, cfg(&h).to_string()).unwrap();
        let b = Brain::with_machine(h.clone(), crate::Machine::test());
        let c = b.cfg();
        let back = |on: bool| post_lora(&b, &Call { body: Some(json!({ "back": on })), local: true, ..Default::default() }).body["ok"] == true;
        let n = || state(&c)["use"]["n"].clone();
        assert!(!back(true));
        let (one, two, three) = (made(&h, 1), made(&h, 2), made(&h, 3));
        say(&h, &one, &Value::Null);
        renew(&h, &c);
        say(&h, &two, &one);
        renew(&h, &c);
        assert!(back(true));
        renew(&h, &c);
        assert_eq!((n(), &view(&c)["again"]), (json!(1), &json!(true)));
        assert!(back(false));
        assert_eq!((n(), &view(&c)["back"]), (json!(2), &json!(true)));
        assert!(back(true));
        assert_eq!(state(&c)["undone"], json!([two["sha256"]]), "for the repair loop to read");
        // The repair loop has gone back too: nothing to say, and nothing left to put back.
        let n_ = improve_history::list(&h).len();
        say(&h, &one, &Value::Null);
        renew(&h, &c);
        assert_eq!((n(), &view(&c)["again"], improve_history::list(&h).len()), (json!(1), &json!(false), n_));
        say(&h, &three, &two);
        renew(&h, &c);
        assert_eq!((n(), &view(&c)["again"]), (json!(3), &json!(false)));
        // Each step is in the model's history, and only the one in use can be undone.
        let l = improve_history::view(&h, &view(&c), |_| String::new());
        let kinds: Vec<&str> = l.iter().map(|n| n["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["live", "live", "back", "live", "back", "live"], "{l:#?}");
        assert!(l[..5].iter().all(|n| n["undo"].is_null()) && l[5]["undo"]["to"] == "lora" && l[1]["replaced"] == "Checkpoint 1" && l[2]["told"] == true);
        // The first one back is the plain model.
        assert_eq!(post_lora(&b, &Call { body: Some(json!({ "back": true })), ..Default::default() }).status, 403);
        let _ = std::fs::remove_dir_all(&h.agent_dir);
    }
}
