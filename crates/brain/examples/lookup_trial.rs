//! Runs questions through the app's own chat loop on a real llama-server, with the web, the clock and Lightwell taken
//! from a file (crates/brain/src/trial.rs). Nothing reaches the internet, and only the tools in `trial::TOOLS` run.
//!
//!     cargo run --release -p lightsmith-brain --example lookup_trial -- <server> <cases.jsonl> <results.jsonl> [options]
//!
//!     <server>            http://127.0.0.1:8080, or another computer's address (plain http)
//!     --saving on|off|both  "Remember what it looks up" (both runs each case twice, each from the start; the default)
//!     --model NAME        the name the app words its requests for, such as qwen3.6:27b (default: what the server says)
//!     --effort low|medium|high|extreme   (default low)
//!     --minutes N         stop a question after N minutes (default 30)
//!     --settings FILE     settings.json keys to add to a fresh profile
//!     --only ID           one case
//!     --skill FILE        a skill file for the profile, with Skills on (again for more; "built-in" for none of your own)
//!     --at-once N         questions at once (default 1); start the server with as many slots (-np N)
//!     --web ADDRESS       every web request goes to this program on this computer (http://127.0.0.1:PORT), not to the
//!                         cases' own pages; docs/lookup-trial.md, "Saved pages"
//!     --carry-on          keep the results already in the file and run only what is missing
//!
//! The case file and the results are described in docs/lookup-trial.md.

use lightsmith_brain::trial::{cases, read, run, Door, How, Saved};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn main() -> Result<(), String> {
    let (mut plain, mut opts, mut skills, mut carry_on) = (Vec::new(), Map::new(), None::<Vec<String>>, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.strip_prefix("--") {
            Some("carry-on") => carry_on = true,
            Some("skill") => {
                let f = args.next().ok_or("--skill needs a file")?;
                let list = skills.get_or_insert_default();
                if f != "built-in" {
                    list.push(read(&f)?);
                }
            }
            Some(k) if ["saving", "model", "effort", "minutes", "settings", "only", "at-once", "web"].contains(&k) => {
                opts.insert(k.into(), json!(args.next().ok_or(format!("--{k} needs a value"))?));
            }
            Some(k) => return Err(format!("no option --{k}")),
            None => plain.push(a),
        }
    }
    let [server, file, results] = plain.as_slice() else { return Err("use: <server> <cases.jsonl> <results.jsonl> [options]".into()) };
    let opt = |k: &str| opts.get(k).and_then(Value::as_str);
    if let Some(bad) = skills.iter().flatten().find(|t| lightsmith_brain::skills::parse(t).is_none()) {
        return Err(format!("not a skill file: {}", bad.lines().take(3).collect::<Vec<_>>().join(" ")));
    }
    let saving: &[bool] = match opt("saving").unwrap_or("both") {
        "on" => &[true],
        "off" => &[false],
        "both" => &[false, true],
        x => return Err(format!("--saving is on, off or both, not {x}")),
    };
    let effort = opt("effort").unwrap_or("low");
    if !["low", "medium", "high", "extreme"].contains(&effort) {
        return Err(format!("--effort is low, medium, high or extreme, not {effort}"));
    }
    let number = |k: &str, or: u64| opt(k).map_or(Ok(or), |v| v.parse::<u64>().ok().filter(|n| *n > 0).ok_or(format!("--{k} is a number")));
    let (minutes, at_once) = (number("minutes", 30)?, number("at-once", 1)? as usize);
    let settings: Value = opt("settings").map_or(Ok(json!({})), |f| serde_json::from_str(&read(f)?).map_err(|e| format!("{f}: {e}")))?;
    let mut list = cases(&read(file)?, file)?;
    list.retain(|c| opt("only").is_none_or(|id| id == c.id));

    let web = opt("web").map(Saved::at).transpose()?;
    if let Some(w) = &web {
        w.there()?;
        if let Some(c) = list.iter().find(|c| c.has_pages()) {
            return Err(format!("{} has \"pages\" of its own, which --web would leave unread", c.id));
        }
    }

    let doors = (0..at_once).map(|i| Door::open(server, i)).collect::<Result<Vec<_>, _>>()?;
    if !doors[0].healthy() {
        return Err(format!("{server} isn't ready: /health doesn't say ok"));
    }
    let model = match opt("model") {
        Some(m) => m.to_string(),
        None => doors[0].json("/v1/models")?["data"][0]["id"].as_str().ok_or("the server names no model; give --model")?.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
    };
    let ctx = doors[0].json("/props").ok().and_then(|p| p["default_generation_settings"]["n_ctx"].as_u64()).unwrap_or(32768);
    eprintln!("{} cases on {model}, {ctx} tokens of context, {at_once} at once", list.len());

    // A run that was stopped may have cut its last line short: whole lines are kept, the rest runs again.
    let kept: Vec<Value> = if carry_on { read(results).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect() } else { vec![] };
    let done: HashSet<(String, bool)> = kept.iter().map(|r| (r["id"].as_str().unwrap_or("").to_string(), r["saving"] == true)).collect();
    let mut out = std::fs::File::create(results).map_err(|e| format!("{results}: {e}"))?;
    for r in &kept {
        writeln!(out, "{r}").map_err(|e| format!("{results}: {e}"))?;
    }
    let out = Mutex::new(out);
    let how = How { settings, model, effort: effort.into(), ctx, most: Duration::from_secs(minutes * 60), skills, seed: None, whole: false, web };
    let work: Vec<_> = list.iter().flat_map(|c| saving.iter().map(move |on| (c, *on))).filter(|(c, on)| !done.contains(&(c.id.clone(), *on))).collect();
    let next = AtomicUsize::new(0);
    let one = |door: &Door| -> Result<(), String> {
        while let Some((case, on)) = work.get(next.fetch_add(1, Ordering::SeqCst)) {
            let began = Instant::now();
            let mut row = run(case, *on, &how, door)?;
            row["model"] = json!(how.model);
            row["effort"] = json!(how.effort);
            // Written as it goes, so a run that is stopped keeps what it has.
            let mut f = out.lock().unwrap();
            writeln!(f, "{row}").and_then(|_| f.flush()).map_err(|e| format!("{results}: {e}"))?;
            eprintln!("{} saving {}: {:.0} s", case.id, if *on { "on" } else { "off" }, began.elapsed().as_secs_f32());
        }
        Ok(())
    };
    std::thread::scope(|s| doors.iter().map(|d| s.spawn(|| one(d))).collect::<Vec<_>>().into_iter().try_for_each(|h| h.join().map_err(|_| "a question crashed".to_string())?))
}
