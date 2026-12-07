// The Playground's MTP page, its jobs (lab-turbo.js planTurbo, startTurbo, bestGuess, turboSaw and useTurbo): the
// same fixed prompt with MTP off, then on at several guess lengths, each on a Lab server of its own; the brain's MTP
// row written into Settings (llamacpp.turbo[<brain>]). Results in <lab>/turbo/<brain>.json, the newest 10.
//
// Group "lab-jobs", cut-over: a Lab job (one at a time, on the run list, stoppable). The view is lab_view.rs
// get_turbo. Each answer is streamed with a connect timeout (lab_play.rs chat_once); Node gives it ten minutes whole.

use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_jobs::slug_of;
use crate::lab_play::{chat_once, keep_record, page_log, round1, Spec};
use crate::lab_run::{card_check, child_env, preflight, start_server, Serve};
use crate::lab_view::{tool, turbo_view};
use crate::Brain;
use serde_json::{json, Value};
use std::path::Path;

/// GUESS, TURBO_CTX and TURBO_PROMPTS.
const GUESS: [i64; 4] = [2, 4, 8, 16];
const TURBO_CTX: u64 = 8192;
fn prompt_text(id: &str) -> Option<&'static str> {
    match id {
        "code" => Some("Write a Python function that reads a CSV file of names and ages and returns the average age. Add a docstring and handle a missing file."),
        "prose" => Some("Explain in two short paragraphs how a bicycle gear system works, for someone who has never fixed a bike."),
        _ => None,
    }
}

pub struct Plan {
    pub main: Value,
    pub draft: Option<Value>,
    pub use_mtp: bool,
    pub guess: Vec<i64>,
    pub prompt: String,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

/// `Number(x)` of a guess length when it is one of GUESS.
fn guess_of(v: &Value) -> Option<i64> {
    let n = js::number(Some(v));
    GUESS.iter().copied().find(|g| *g as f64 == n)
}

/// planTurbo.
pub fn plan_turbo(b: &Brain, c: &Value) -> Plan {
    let v = turbo_view(b);
    let mut p = Plan { main: Value::Null, draft: None, use_mtp: false, guess: vec![], prompt: "code".into(), problems: vec![], notes: vec![] };
    let want = js::string_or_empty(get(c, "brain"));
    let Some(main) = v["brains"].as_array().and_then(|a| a.iter().find(|x| js::string(x.get("id")) == want)).cloned() else {
        p.problems.push("Pick the main brain.".into());
        return p;
    };
    let name = js::string(main.get("name"));
    p.use_mtp = get(c, "guesser") == Some(&json!("own"));
    if p.use_mtp && main["mtp"] != true {
        p.problems.push(format!("{name} doesn't carry its own guesser. Pick a draft brain instead."));
    }
    let drafts = main["drafts"].as_array().cloned().unwrap_or_default();
    let dwant = js::string_or_empty(get(c, "draft"));
    p.draft = if p.use_mtp { None } else { drafts.iter().find(|d| js::string(d.get("id")) == dwant).cloned() };
    if !p.use_mtp && p.draft.is_none() {
        p.problems.push(if drafts.is_empty() {
            format!("There's no smaller brain from {name}'s family here to guess for it. Get one from Get models (the smallest of the same family is best), or use a brain that carries its own guesser.")
        } else {
            "Pick a draft brain.".into()
        });
    }
    if let Some(d) = p.draft.as_ref().filter(|d| d["fits"] != true) {
        p.problems.push(format!(
            "Not enough room next to {name} for {}: both together need about {} GB on the card. Try a smaller draft or a smaller size of {name} (the quantization ladder shows them).",
            js::string(d.get("name")),
            js::string(d.get("needGB"))
        ));
    }
    // [].concat(c.guess || GUESS)
    let asked: Vec<Value> = match get(c, "guess").filter(|g| truthy(Some(g))) {
        Some(Value::Array(a)) => a.clone(),
        Some(x) => vec![x.clone()],
        None => GUESS.iter().map(|g| json!(g)).collect(),
    };
    let mut guess: Vec<i64> = asked.iter().filter_map(guess_of).collect();
    guess.sort_unstable();
    guess.dedup();
    p.guess = guess;
    if p.guess.is_empty() {
        p.problems.push("Pick at least one guess length.".into());
    }
    let pr = js::string_or_empty(get(c, "prompt").filter(|x| x.is_string()));
    p.prompt = if prompt_text(&pr).is_some() { pr } else { "code".into() };
    let t = tool(&b.cfg(), &b.machine, "llama-server");
    if !t.found {
        p.problems.push(format!("{} isn't in Bob's engine folder. Settings > Engines: the built-in engine has it.", crate::lab_run::base(&t.path)));
    }
    if p.use_mtp {
        p.notes.push(format!("{name} guesses with its own multi-token head, so nothing else loads."));
    }
    p.notes.push("MTP helps most on code and plain writing, least on creative writing at a high temperature, and not at all if the draft doesn't fit next to the main brain.".into());
    p.main = main;
    p
}

/// `Math.round((Number(n) || 0) * 10) / 10 || null`.
fn tps_of(t: &Value) -> Value {
    let n = js::number(t.get("predicted_per_second"));
    let r = round1(if n.is_nan() { 0.0 } else { n });
    if r == 0.0 || r.is_nan() {
        Value::Null
    } else {
        js::num(r)
    }
}

/// bestGuess: the guess length that was fastest, if MTP beat Off at all.
pub fn best_guess(rows: &[Value]) -> Value {
    let f = |x: &Value| js::number(x.get("tps"));
    let off = rows.iter().find(|x| x["guess"] == 0).map(f).filter(|n| !n.is_nan()).unwrap_or(0.0);
    let mut on: Vec<&Value> = rows.iter().filter(|x| js::number(x.get("guess")) > 0.0 && truthy(x.get("tps"))).collect();
    on.sort_by(|a, b| (f(b) - f(a)).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal));
    match on.first() {
        Some(o) if off != 0.0 && f(o) > off * 1.03 => json!({ "guess": o["guess"], "times": js::num(js::round((f(o) / off) * 100.0) / 100.0) }),
        _ => Value::Null,
    }
}

/// turboSaw: the line under the results.
pub fn turbo_saw(rec: &Value) -> String {
    let rows = rec["rows"].as_array().cloned().unwrap_or_default();
    let off = rows.iter().find(|x| x["guess"] == 0);
    let mut parts = vec![];
    if rec["best"].is_object() {
        parts.push(format!(
            "Fastest at {} words ahead: {}x the speed with MTP off ({} words a second).",
            js::string(rec["best"].get("guess")),
            js::string(rec["best"].get("times")),
            off.map(|o| js::string(o.get("tps"))).unwrap_or_else(|| "undefined".into())
        ));
    } else {
        parts.push(format!("MTP didn't make {} faster here. The guesser might not match it well, or the main brain spills out of the card.", js::string(rec["brain"].get("name"))));
    }
    let hi: Vec<&Value> = rows.iter().filter(|x| !x["accept"].is_null()).collect();
    if hi.len() > 1 {
        let list: Vec<String> = hi.iter().map(|x| format!("{}% at {}", js::string(x.get("accept")), js::string(x.get("guess")))).collect();
        parts.push(format!("Longer guesses get fewer right ({}), which is why more isn't always faster.", list.join(", ")));
    }
    parts.push(if rows.iter().all(|x| x["same"] == true) {
        "The words came out exactly the same every time.".into()
    } else {
        "A few words came out differently in some runs; at temperature 0 that is the card rounding numbers in a different order, not the guesser choosing the words.".into()
    });
    parts.join(" ")
}

/// startTurbo: MTP off, then on at each guess length, as a Lab job.
pub fn start_turbo(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan_turbo(b, c);
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    if let Some(ask) = card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let all = crate::lab::lab_brains(&cfg, &b.machine);
    let find = |id: &Value| all.iter().find(|x| x.get("id") == Some(id)).cloned();
    let main = find(&p.main["id"]).ok_or("Pick the main brain.")?;
    let draft = p.draft.as_ref().and_then(|d| find(&d["id"]));
    let exe = tool(&cfg, &b.machine, "llama-server").path;
    let mname = js::string(p.main.get("name"));
    let mut steps = vec![("off".to_string(), "MTP off: the main brain on its own".to_string())];
    steps.extend(p.guess.iter().map(|n| (format!("g{n}"), format!("MTP on, guessing {n} words ahead"))));
    let spec = Spec::new("turbo", format!("MTP for {mname}"), p.main["id"].clone(), p.main["name"].clone(), steps);
    crate::lab_play::run_job(b, &cfg, spec, move |x| {
        let log = page_log(&x.cfg, "turbo");
        let msg = vec![json!({ "role": "user", "content": prompt_text(&p.prompt).unwrap_or("") })];
        let env = child_env(x.b);
        let gguf = js::string(main.get("gguf"));
        let one = |args: Vec<String>, cpu_ok: bool| -> Result<(String, Value, &'static str), String> {
            let srv = start_server(Path::new(&exe), &gguf, Serve { ctx: Some(TURBO_CTX), args, card_only: !cpu_ok, ..Serve::default() }, &env, &x.stop, &log)?;
            let a = chat_once(srv.port, &msg, 300, false, &x.stop)?;
            Ok((a.text, a.timings, srv.place))
        };
        x.set("off", "running", None);
        let (off_text, off_t, place) = one(vec![], true)?;
        x.set("off", "done", None);
        let mut rows = vec![json!({ "guess": 0, "label": "Off", "tps": tps_of(&off_t), "accept": null, "same": true })];
        for (i, n) in p.guess.iter().enumerate() {
            let id = format!("g{n}");
            x.set(&id, "running", None);
            // The engines the Lab runs refuse the old --draft-max/--draft-min names and won't start.
            let args: Vec<String> = if p.use_mtp {
                let mut a = vec!["--spec-type".to_string(), "draft-mtp".into()];
                a.extend(crate::engine::extras::draft_num_args(0, Some(*n), None));
                a
            } else {
                let d = draft.as_ref().ok_or("Pick a draft brain.")?;
                let mut a = vec!["-md".to_string(), js::string(d.get("gguf"))];
                a.extend(crate::engine::extras::draft_num_args(0, Some(*n), Some(0)));
                a.extend(["-ngld".to_string(), "99".into()]);
                a
            };
            let (text, t, _) = one(args, false)?;
            let num = |k: &str| {
                let v = js::number(t.get(k));
                if v.is_nan() {
                    0.0
                } else {
                    v
                }
            };
            let (dn, da) = (num("draft_n"), num("draft_n_accepted"));
            rows.push(json!({
                "guess": n, "label": format!("{n} ahead"), "tps": tps_of(&t),
                "accept": if dn != 0.0 { js::num(js::round((100.0 * da) / dn)) } else { Value::Null }, "same": text == off_text,
            }));
            x.progress((100.0 * (i as f64 + 2.0)) / (p.guess.len() as f64 + 1.0), None);
            x.set(&id, "done", None);
        }
        let now = crate::lab_play::now();
        let guesser = match (&p.use_mtp, &p.draft) {
            (true, _) => json!({ "own": true, "name": "its own guesser" }),
            (false, Some(d)) => json!({ "id": d["id"], "name": d["name"] }),
            _ => Value::Null,
        };
        let best = best_guess(&rows);
        let mut rec = json!({
            "at": js::num(now), "when": crate::lab_play::day(now), "brain": { "id": p.main["id"], "name": p.main["name"] }, "guesser": guesser,
            "prompt": p.prompt, "where": place, "rows": rows, "best": best,
        });
        let saw = turbo_saw(&rec);
        rec["saw"] = json!(saw);
        keep_record(&lab_dir(&x.cfg).join("turbo").join(format!("{}.json", slug_of(p.main.get("id")))), &rec, 10)?;
        Ok(json!({ "turbo": rec, "saw": saw }))
    })
}

/// useTurbo: the main brain's MTP row, on, with the guesser and length from the run (or off).
pub fn use_turbo(b: &Brain, c: &Value) -> Result<Value, String> {
    let v = turbo_view(b);
    let want = js::string_or_empty(get(c, "brain"));
    let main = v["brains"].as_array().and_then(|a| a.iter().find(|x| js::string(x.get("id")) == want)).cloned().ok_or("Pick the main brain.")?;
    let name = js::string(main.get("name"));
    let id = js::string(main.get("id"));
    let save = |patch: Value| crate::config::Settings::open(&b.home, &b.machine).save(&patch).map_err(|e| e.to_string());
    if get(c, "off") == Some(&json!(true)) {
        let mut patch = json!({ "llamacpp": { "turbo": {} } });
        patch["llamacpp"]["turbo"][&id] = Value::Null;
        save(patch)?;
        return Ok(json!({ "line": format!("MTP is off for {name}.") }));
    }
    let own = get(c, "guesser") == Some(&json!("own"));
    if own && main["mtp"] != true {
        return Err(format!("{name} doesn't carry its own guesser."));
    }
    let dwant = js::string_or_empty(get(c, "draft"));
    let d = if own { None } else { main["drafts"].as_array().and_then(|a| a.iter().find(|x| js::string(x.get("id")) == dwant)).cloned() };
    if !own && d.is_none() {
        return Err("Pick a draft brain.".into());
    }
    if let Some(d) = d.as_ref().filter(|d| d["fits"] != true) {
        return Err(format!("{} doesn't fit next to {name} on this card.", js::string(d.get("name"))));
    }
    let max = get(c, "guess").and_then(guess_of).unwrap_or(8);
    let mut patch = json!({ "llamacpp": { "turbo": {} } });
    patch["llamacpp"]["turbo"][&id] = json!({ "on": true, "mtp": own, "draft": d.as_ref().map(|d| d["id"].clone()).unwrap_or(json!("")), "max": max });
    save(patch)?;
    let with = match &d {
        Some(d) => format!("with {} guessing", js::string(d.get("name"))),
        None => "with its own guesser".into(),
    };
    Ok(json!({ "line": format!("MTP is on for {name}, {with} {max} words ahead. It starts the next time {name} loads; Settings, Engines, MTP has the switch.") }))
}

/// The POST half of turboRoute (lab-pages.js has checked the Lab is on and read the body): plan from anywhere; start
/// and use from this computer only.
pub fn post(b: &Brain, what: &str, c: &Value, local: bool) -> Option<Result<Value, (u16, String)>> {
    let bad = |e: String| (400, e);
    match what {
        "plan" => {
            let x = plan_turbo(b, c);
            Some(Ok(json!({ "problems": x.problems, "notes": x.notes })))
        }
        _ if !local => Some(Err((403, "Lab jobs can only be started on this replicant matrix itself for now.".into()))),
        "start" => Some(start_turbo(b, c).map_err(bad)),
        "use" => Some(use_turbo(b, c).map_err(bad)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fastest_guess_and_the_line_under_it() {
        let rows = vec![
            json!({ "guess": 0, "label": "Off", "tps": 40.0, "accept": null, "same": true }),
            json!({ "guess": 4, "label": "4 ahead", "tps": 61.2, "accept": 72, "same": true }),
            json!({ "guess": 8, "label": "8 ahead", "tps": 55.0, "accept": 51, "same": false }),
        ];
        assert_eq!(best_guess(&rows), json!({ "guess": 4, "times": 1.53 }));
        let rec = json!({ "brain": { "name": "Small" }, "rows": rows, "best": best_guess(&rows) });
        assert_eq!(
            turbo_saw(&rec),
            "Fastest at 4 words ahead: 1.53x the speed with MTP off (40 words a second). Longer guesses get fewer right (72% at 4, 51% at 8), which is why more isn't always faster. A few words came out differently in some runs; at temperature 0 that is the card rounding numbers in a different order, not the guesser choosing the words."
        );
        let slow = vec![json!({ "guess": 0, "tps": 40.0, "accept": null, "same": true }), json!({ "guess": 2, "tps": 41.0, "accept": 90, "same": true })];
        assert_eq!(best_guess(&slow), Value::Null);
        assert_eq!(tps_of(&json!({ "predicted_per_second": 12.345 })), json!(12.3));
        assert_eq!(tps_of(&json!({})), Value::Null);
        assert_eq!(guess_of(&json!("8")), Some(8));
        assert_eq!(guess_of(&json!(3)), None);
    }
}
