// The Forge's four rented ways that Bob left "not ready" (Lab gap list item 12, 7 Dec 2026): fold experts, blend two
// models cut from one parent, stitch whole models in as experts, and teach a model to need fewer experts per word.
// Plus the rental watchdog (download floor and quiet stop, model-lab/kit-common/safety.sh) on the Forge's run card.
//
// Here: the method cards, the plan fields, the gate on the purchase card and the watchdog's files read back. The Forge
// itself is in model-lab/ (Lightsmith's); run.sh runs each way, and each way's science is its own script in forge/pod/
// from the Models project (contract: model-lab/forge/pod/WAYS.md). A way is ready when that script is there; until then
// its card says it waits, its plan can still be written and saved, and the purchase card refuses to start it. Nothing
// here rents, starts or stops anything (that is forge_run.rs). Asks: docs/handoffs/between-projects.md (G12).

use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::Path;

/// The ways, in the order Bob's table lists them, with the Forge script that makes each one ready.
pub const WAYS: [(&str, &str); 4] = [("blend", "blend.py"), ("fold", "fold.py"), ("stitch", "stitch.py"), ("fewer", "fewer.py")];

/// Whether the Forge at `dir` has the step for `way` (its script in forge/pod/).
pub fn way_ready(dir: &str, way: &str) -> bool {
    let Some((_, script)) = WAYS.iter().find(|(w, _)| *w == way) else { return false };
    !dir.is_empty() && js::exists(&Path::new(dir).join("forge").join("pod").join(script))
}

const UNPROVEN: &str = "Unproven in our lab, as we have yet to test: make it once beside a plain run of the same size and compare before keeping it.";
const WAITING: &str = "Waiting on the Forge: the recipe for this way (its script, from the Models project) is not here yet. You can write and save a plan for it now; the purchase card starts it once the Forge can run it.";

fn waiting_why(way: &str) -> &'static str {
    match way {
        "fold" => "This Forge copy has no fold step (forge/pod/fold.py, Forge build 21 or later). Update the Forge, then plan it here.",
        _ => WAITING,
    }
}

fn plain_name(way: &str) -> &'static str {
    match way {
        "fold" => "fold experts",
        "blend" => "blend two models",
        "stitch" => "stitch models in as experts",
        _ => "teach a model to need fewer experts",
    }
}

/// Bob's method table with the four ways brought up to date: each one opens the run form, and is ready only when the
/// Forge has its step.
pub fn methods(table: &Value, dir: &str) -> Value {
    let mut out = table.clone();
    if let Some(list) = out.as_array_mut() {
        for m in list.iter_mut() {
            let id = m.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            if !WAYS.iter().any(|(w, _)| *w == id) {
                continue;
            }
            let ready = way_ready(dir, &id);
            let o = m.as_object_mut().unwrap();
            o.insert("ready".into(), json!(ready));
            o.insert("use".into(), json!("forge"));
            o.insert("why".into(), json!(if ready { "" } else { waiting_why(&id) }));
            let tip = UNPROVEN;
            if let Some(Value::Array(t)) = o.get_mut("tips") {
                if !t.iter().any(|x| x.as_str() == Some(tip)) {
                    t.push(json!(tip));
                }
            }
        }
        // Lightsmith's own card, last: the free way that runs here (lab_experts.rs).
        list.push(json!({
            "id": "experts", "title": "Experts from several models", "where": "here", "ready": true, "use": "home",
            "what": "2 to 8 models of the same kind and size become the experts of one new model, with a small router that picks the experts for each word.",
            "tips": ["Use fine-tunes of one parent, stored the same way (all Q4_K_M, or all full size).", "The router is untrained. Fine-tune the new model before you rely on it.", UNPROVEN]
        }));
    }
    out
}

/// Letters, digits, _, space, . - / and : only (a model the Forge made, or hf:owner/name), trimmed, `max` long.
fn name(v: Option<&Value>, max: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let kept: String = s.chars().filter(|c| js::word(*c) || matches!(c, ' ' | '.' | '-' | '/' | ':')).collect();
    js::slice(js::trim(&kept), max)
}

fn int_in(v: Option<&Value>, lo: f64, hi: f64) -> Option<f64> {
    let n = js::number(v);
    (n.is_finite() && n >= lo && n <= hi).then(|| n.round())
}

/// The fold switch of one model in the form, into its plan rung (Forge build 21 reads `fold: true`).
pub fn fold_rung(form_rung: &Value, out: &mut Map<String, Value>) -> bool {
    if get(form_rung, "fold") != Some(&json!(true)) {
        return false;
    }
    out.insert("fold".into(), json!(true));
    true
}

/// The form's blend, stitch and fewer-experts parts, into the plan. Each one is off when its key is missing, so a form
/// without them writes the same plan as before.
pub fn ways_to_plan(form: &Value, folded: bool, start_pick: &str, plan: &mut Map<String, Value>, problems: &mut Vec<String>, notes: &mut Vec<String>) {
    if folded {
        notes.push("Folding blends each dropped expert into the kept expert most like it, instead of throwing it away. It is unproven in our lab, as we have yet to test: make one model both ways (fold and plain cut) and compare. The Forge folds only when the experts are stored as one tensor per layer; otherwise that model stops and says so.".into());
    }
    if let Some(bl) = form.get("blend").filter(|v| truthy(Some(v)) && v.is_object()) {
        let with = name(get(bl, "with"), 80);
        let share = js::number(get(bl, "share"));
        let share = if share.is_finite() { share.clamp(0.1, 0.9) } else { 0.5 };
        if with.is_empty() {
            problems.push("Blend: pick the second model to blend with.".into());
        } else if !start_pick.is_empty() && start_pick.trim_start_matches("forge:") == with.trim_start_matches("forge:") {
            problems.push("Blend: the second model is the one you start from. Pick another model cut from the same parent.".into());
        }
        plan.insert("blend".into(), json!({ "with": with, "share": js::num((share * 100.0).round() / 100.0) }));
        notes.push("A blend keeps what both models kept and mixes what both relearned. Both must be cut from the same parent model, and a blend can't know anything neither parent knew.".into());
    }
    if let Some(st) = form.get("stitch").filter(|v| truthy(Some(v)) && v.is_object()) {
        let mut experts: Vec<String> = vec![];
        for x in get(st, "experts").and_then(Value::as_array).map(|a| a.as_slice()).unwrap_or(&[]).iter().take(8) {
            let n = name(Some(x), 120);
            if !n.is_empty() && !experts.contains(&n) {
                experts.push(n);
            }
        }
        if experts.len() < 2 {
            problems.push("Stitch: pick at least two models to become the experts.".into());
        }
        plan.insert("stitch".into(), json!({ "experts": experts }));
        notes.push("Stitching makes a new mixture-of-experts model whose experts are whole models, with a new router. The first model in this run is the stitched one, whole (its experts are not cut), and the seams show until it is taught back, so it is healed like any cut.".into());
    }
    if let Some(fw) = form.get("fewer").filter(|v| truthy(Some(v)) && v.is_object()) {
        match int_in(get(fw, "top_k"), 1.0, 64.0) {
            None => problems.push("Fewer experts: how many experts per word should it stay sharp at (1 to 64)?".into()),
            Some(k) => {
                let mut check: Vec<f64> = get(fw, "check_at").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| int_in(Some(x), 1.0, 64.0)).collect()).unwrap_or_default();
                if !check.contains(&k) {
                    check.push(k);
                }
                check.sort_by(|a, b| a.partial_cmp(b).unwrap());
                check.dedup();
                check.truncate(6);
                if check.len() < 2 {
                    notes.push("Fewer experts: check it at more than one experts-per-word setting, not just the one it was taught for.".into());
                }
                plan.insert("fewer".into(), json!({ "top_k": js::num(k), "check_at": check.into_iter().map(js::num).collect::<Vec<_>>() }));
            }
        }
    }
}

/// Which of the four ways a saved plan uses.
pub fn ways_in(plan: &Value) -> Vec<&'static str> {
    let folded = get(plan, "rungs").and_then(Value::as_array).is_some_and(|a| a.iter().any(|r| get(r, "fold") == Some(&json!(true))));
    WAYS.iter().map(|(w, _)| *w).filter(|w| if *w == "fold" { folded } else { truthy(get(plan, w)) }).collect()
}

/// The purchase card's refusals for ways the Forge can't run yet.
pub fn waiting_problems(plan: &Value, dir: &str, found: bool) -> Vec<String> {
    if !found {
        return vec![];
    }
    ways_in(plan)
        .into_iter()
        .filter(|w| !way_ready(dir, w))
        .map(|w| format!("This plan asks the Forge to {}, and this Forge can't do that yet (its recipe, from the Models project, is not here). The plan stays saved until it is.", plain_name(w)))
        .collect()
}

// ---------------------------------------------------------------- the rental watchdog

/// Where the Forge brings the watchdog's files home: <forge>/out/forge/safety/<run>-<rental start>/, the folder that
/// safety/latest.txt names (forge.mjs fetchSafety), with safety.log, download-rate.log, STOPPED.txt and
/// DOWNLOAD-SLOW.txt as model-lab/kit-common/safety.sh writes them on the GPU. None before the first rental.
pub fn safety_dir(dir: &str) -> Option<std::path::PathBuf> {
    let root = Path::new(dir).join("out").join("forge").join("safety");
    let latest = std::fs::read_to_string(root.join("latest.txt")).ok()?;
    let name = latest.trim();
    let safe = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) && name != "." && name != "..";
    safe.then(|| root.join(name))
}

fn lines(p: &Path) -> Vec<String> {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).replace("\r\n", "\n").lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default()
}

/// "2026-12-06T10:00:00Z rest" split into its time and the rest.
fn stamped(l: &str) -> (String, String) {
    match l.split_once(' ') {
        Some((t, rest)) if t.len() >= 20 && t.as_bytes()[4] == b'-' && t.ends_with('Z') => (t.to_string(), rest.to_string()),
        _ => (String::new(), l.to_string()),
    }
}

fn setting(line: &str, key: &str, unit: &str) -> Option<f64> {
    let at = line.find(&format!("{key}="))? + key.len() + 1;
    let rest = &line[at..];
    let end = rest.find(unit).unwrap_or(rest.len());
    rest[..end].trim_start_matches('$').parse().ok()
}

/// What the watchdog says about the last Forge run, read from its own files. Null when the run left none (a Forge
/// that doesn't load the watchdog yet, or no run so far).
pub fn watchdog(dir: &str) -> Value {
    if dir.is_empty() {
        return Value::Null;
    }
    let Some(d) = safety_dir(dir) else { return Value::Null };
    let log = lines(&d.join("safety.log"));
    let Some(start) = log.iter().rev().find(|l| stamped(l).1.starts_with("safety start")) else { return Value::Null };
    let (since, start_line) = stamped(start);
    let quiet = setting(&start_line, "quiet-stop", "s");
    let floor = setting(&start_line, "download-floor", "MB/s");
    let cap = setting(&start_line, "cap", " ");
    let rates = lines(&d.join("download-rate.log"));
    let last_rate = rates.iter().rev().find(|l| stamped(l).1.contains(" MB/s over ")).map(|l| {
        let (at, rest) = stamped(l);
        let mbs: Option<f64> = rest.split(' ').next().and_then(|x| x.parse().ok());
        json!({ "at": at, "mbs": mbs.map(js::num), "line": crate::forge::scrub(&rest) })
    });
    let stopped = lines(&d.join("STOPPED.txt")).last().map(|l| {
        let (at, why) = stamped(l);
        json!({ "at": at, "why": crate::forge::scrub(&why) })
    });
    let warnings: Vec<String> = log.iter().filter(|l| stamped(l).1.starts_with("WARNING")).rev().take(3).map(|l| crate::forge::scrub(&stamped(l).1)).collect();
    json!({
        "since": since,
        "quietStopMinutes": quiet.map(|s| js::num((s / 60.0 * 10.0).round() / 10.0)),
        "downloadFloorMBs": floor.map(js::num),
        "capDollars": cap.map(js::num),
        "lastRate": last_rate,
        "stopped": stopped,
        "warnings": warnings,
    })
}

/// GET /api/lab/forge/watchdog: the watchdog of the last Forge run, from its files only (whether a run is going is the
/// Forge view's to say).
pub fn get_watchdog(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let dir = crate::lab_pages::forge_dir(&cfg, &b.machine);
    Reply::ok(json!({ "found": !dir.is_empty(), "watchdog": watchdog(&dir) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp folder removed when the test ends.
    struct Tmp(std::path::PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("ls-forge-ways-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn forge_with(tag: &str, scripts: &[&str]) -> Tmp {
        let t = Tmp::new(tag);
        let pod = t.path().join("forge").join("pod");
        std::fs::create_dir_all(&pod).unwrap();
        for s in scripts {
            std::fs::write(pod.join(s), "").unwrap();
        }
        t
    }

    fn table() -> Value {
        json!([
            { "id": "mix", "ready": true, "use": "home", "why": "", "tips": [] },
            { "id": "blend", "ready": false, "use": "", "why": "Needs a rented card and the next Forge build.", "tips": ["Both must be cut from the same Bob."] },
            { "id": "fold", "ready": false, "use": "", "why": "x", "tips": [] },
            { "id": "stitch", "ready": false, "use": "", "why": "x", "tips": [] },
            { "id": "fewer", "ready": false, "use": "", "why": "x", "tips": [] }
        ])
    }

    #[test]
    fn a_way_is_ready_only_when_the_forge_has_its_step() {
        let t = forge_with("ready", &["fold.py"]);
        let dir = t.path().to_string_lossy().to_string();
        let m = methods(&table(), &dir);
        assert_eq!(m[0], table()[0], "other methods are left alone");
        assert_eq!((m[5]["id"].clone(), m[5]["ready"].clone()), (json!("experts"), json!(true)), "the free way comes last");
        assert_eq!(m[2]["ready"], json!(true));
        assert_eq!(m[2]["why"], json!(""));
        for i in [1, 3, 4] {
            assert_eq!(m[i]["ready"], json!(false));
            assert_eq!(m[i]["use"], json!("forge"), "every way opens the form, ready or not");
            assert!(m[i]["why"].as_str().unwrap().starts_with("Waiting on the Forge"));
        }
        assert_eq!(m[1]["tips"].as_array().unwrap().len(), 2);
        let none = methods(&table(), "");
        assert!(none[2]["why"].as_str().unwrap().contains("fold.py"));
    }

    #[test]
    fn the_ways_go_into_the_plan_and_are_off_when_missing() {
        let (mut plan, mut p, mut n) = (Map::new(), vec![], vec![]);
        ways_to_plan(&json!({}), false, "", &mut plan, &mut p, &mut n);
        assert!(plan.is_empty() && p.is_empty() && n.is_empty());

        let form = json!({
            "blend": { "with": "forge:Riker<script>", "share": 2 },
            "stitch": { "experts": ["forge:A", "hf:o/b", "forge:A", ""] },
            "fewer": { "top_k": 3.4, "check_at": [8, 2, "x", 99, 2] }
        });
        ways_to_plan(&form, true, "forge:Bill", &mut plan, &mut p, &mut n);
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(plan["blend"], json!({ "with": "forge:Rikerscript", "share": 0.9 }));
        assert_eq!(plan["stitch"], json!({ "experts": ["forge:A", "hf:o/b"] }));
        assert_eq!(plan["fewer"], json!({ "top_k": 3, "check_at": [2, 3, 8] }));
        assert_eq!(n.len(), 3);
        assert!(n[0].contains("unproven in our lab"));
    }

    #[test]
    fn the_ways_say_what_is_missing() {
        let (mut plan, mut p, mut n) = (Map::new(), vec![], vec![]);
        let form = json!({ "blend": { "with": "Bill" }, "stitch": { "experts": ["one"] }, "fewer": { "top_k": 0 } });
        ways_to_plan(&form, false, "forge:Bill", &mut plan, &mut p, &mut n);
        assert_eq!(p.len(), 3);
        assert!(p[0].contains("the one you start from"));
        assert!(p[1].starts_with("Stitch"));
        assert!(p[2].starts_with("Fewer experts"));
        let (mut plan, mut p) = (Map::new(), vec![]);
        ways_to_plan(&json!({ "blend": { "with": "" }, "fewer": { "top_k": 4 } }), false, "", &mut plan, &mut p, &mut n);
        assert_eq!(p, vec!["Blend: pick the second model to blend with.".to_string()]);
        assert_eq!(plan["fewer"]["check_at"], json!([4]));
        assert!(n.last().unwrap().contains("more than one"));
    }

    #[test]
    fn a_rung_folds_only_when_asked() {
        let mut o = Map::new();
        assert!(!fold_rung(&json!({ "fold": "yes" }), &mut o));
        assert!(o.is_empty());
        assert!(fold_rung(&json!({ "fold": true }), &mut o));
        assert_eq!(o["fold"], json!(true));
    }

    #[test]
    fn the_purchase_card_refuses_ways_the_forge_cant_run() {
        let t = forge_with("card", &["fold.py", "fewer.py"]);
        let dir = t.path().to_string_lossy().to_string();
        let plan = json!({ "rungs": [{ "keep": 64, "fold": true }], "blend": { "with": "x" }, "fewer": { "top_k": 2 } });
        assert_eq!(ways_in(&plan), vec!["blend", "fold", "fewer"]);
        let p = waiting_problems(&plan, &dir, true);
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("blend two models"));
        assert!(waiting_problems(&plan, "", false).is_empty(), "a missing Forge already says so");
        assert!(waiting_problems(&json!({ "rungs": [{ "keep": 8 }] }), &dir, true).is_empty());
    }

    #[test]
    fn the_watchdog_reads_its_own_files() {
        let t = Tmp::new("watch");
        let dir = t.path().to_string_lossy().to_string();
        assert_eq!(watchdog(&dir), Value::Null, "no run, no watchdog");
        let root = t.path().join("out").join("forge").join("safety");
        std::fs::create_dir_all(root.join("run-a-1")).unwrap();
        std::fs::write(root.join("latest.txt"), "../escape").unwrap();
        assert_eq!(safety_dir(&dir), None, "latest.txt names a folder inside safety/ only");
        std::fs::write(root.join("latest.txt"), "run-a-1\n").unwrap();
        let d = safety_dir(&dir).unwrap();
        std::fs::write(d.join("safety.log"), "2026-12-06T10:00:00Z safety start cap=$40 live=90s quiet-stop=900s download-floor=20MB/s roots=/workspace/out\r\n2026-12-06T10:05:00Z WARNING: live delta 000004 is 120 MB (over KC_LIVE_WARN_MB=100)\n").unwrap();
        std::fs::write(d.join("download-rate.log"), "2026-12-06T10:01:00Z download start into /w/m (floor 20 MB/s): hf download x\n2026-12-06T10:02:00Z 2 MB/s over 60 s (disk 2, network 1), 120 MB in /w/m\n").unwrap();
        let w = watchdog(&dir);
        assert_eq!(w["since"], json!("2026-12-06T10:00:00Z"));
        assert_eq!(w["quietStopMinutes"], json!(15));
        assert_eq!(w["downloadFloorMBs"], json!(20));
        assert_eq!(w["capDollars"], json!(40));
        assert_eq!(w["lastRate"]["mbs"], json!(2));
        assert_eq!(w["stopped"], Value::Null);
        assert_eq!(w["warnings"].as_array().unwrap().len(), 1);
        std::fs::write(d.join("STOPPED.txt"), "2026-12-06T10:04:00Z DOWNLOAD TOO SLOW: 2 MB/s over the last 240 s into /w/m (floor 20 MB/s, KC_DL_MIN_MBS)\n").unwrap();
        let w = watchdog(&dir);
        assert_eq!(w["stopped"]["at"], json!("2026-12-06T10:04:00Z"));
        assert!(w["stopped"]["why"].as_str().unwrap().starts_with("DOWNLOAD TOO SLOW"));
    }
}
