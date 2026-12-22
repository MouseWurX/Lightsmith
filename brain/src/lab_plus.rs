// My Lab's extras, Lab items 101 to 112 (lab-plus.js, its POST half; the view is lab_view.rs get_plus): the three
// switches, the blind taste test, Check the judge first, Save a chat question to the Lab, Run again with one change,
// Before and after Teach it, the Safety check, Share a recipe as a small file, and Clean a lesson set.
//
// Group "lab-jobs", cut-over: the taste test, the judge check, Before and after and the Safety check are Lab jobs (one
// at a time, on the run list, stoppable; lab_play.rs run_job) on a Lab server of their own. Each answer is streamed
// with a connect timeout (lab_play.rs chat_once); Node gives it ten minutes whole.
//
// Divergences, on purpose: Node's crypto.randomInt picks which side a taste-test answer shows on; here a fresh
// RandomState hash does, so the side is still unguessable. A body field of the wrong type gives this module's own
// words where Node would throw a TypeError (the page never sends one).

use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lesson_sets};
use crate::lab_jobs::{slug_of, write_json};
use crate::lab_play::{chat_once, page_log, Spec};
use crate::lab_run::{card_check, child_env, preflight, start_server, Serve};
use crate::lab_view::tool;
use crate::Brain;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// lab-plus-core.js JUDGE_MIN; lab-plus.js TASTE_MIN, TASTE_MAX, BA_COUNT, NEAR.
const JUDGE_MIN: usize = 20;
const TASTE_MIN: usize = 3;
const TASTE_MAX: usize = 20;
const BA_COUNT: usize = 10;
const NEAR: f64 = 0.8;
const MY_QUESTIONS: &str = "my-questions";
const EXTRAS: [&str; 3] = ["hoverWords", "tellPhone", "saveQuestions"];

fn taste_questions() -> Vec<String> {
    crate::voice::tables()["labView"]["taste"]["questions"].as_array().into_iter().flatten().map(|q| js::string(Some(q))).collect()
}

/// lab-jobs.js readJson: the file's JSON (a byte-order mark makes it fail), or the default.
fn read_json(f: &Path, d: Value) -> Value {
    js::read_json_strict(f).unwrap_or(d)
}

fn save(f: &Path, v: &Value) -> Result<(), String> {
    write_json(f, v).map_err(|e| e.to_string())
}

/// `String(t || '').slice(0, n)`.
fn cut(t: &str, n: usize) -> String {
    js::slice(t, n)
}

fn brain_of(b: &Brain, cfg: &Value, id: Option<&Value>) -> Option<Value> {
    let want = js::string_or_empty(id);
    crate::lab::lab_brains(cfg, &b.machine).into_iter().find(|x| js::string(x.get("id")) == want)
}

fn server_problem(b: &Brain, cfg: &Value, tail: &str) -> Option<String> {
    let t = tool(cfg, &b.machine, "llama-server");
    (!t.found).then(|| format!("{} isn't in Bob's engine folder.{tail}", crate::lab_run::base(&t.path)))
}

fn taste_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("taste")
}

fn read_pairs(cfg: &Value) -> Vec<Value> {
    read_json(&taste_dir(cfg).join("pairs.json"), json!([])).as_array().cloned().unwrap_or_default()
}

fn usable(pairs: &[Value]) -> Vec<Value> {
    pairs.iter().filter(|p| p.get("pick") == Some(&json!("a")) || p.get("pick") == Some(&json!("b"))).cloned().collect()
}

fn picked_at(p: &Value) -> f64 {
    if truthy(p.get("pickedAt")) {
        js::number(p.get("pickedAt"))
    } else {
        0.0
    }
}

/// A random bit, for which side an answer shows on.
fn coin() -> bool {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() & 1 == 1
}

// ---------------------------------------------------------------- the three switches

/// setExtra: one of My Lab's switches, saved in Settings, and told to the pages (the chat's Save to Lab button).
pub fn set_extra(b: &Brain, key: &str, on: bool) -> Result<Value, String> {
    if !EXTRAS.contains(&key) {
        return Err("There's no Lab switch called that.".into());
    }
    let cfg = b.cfg();
    let mut next = Map::new();
    for k in EXTRAS {
        next.insert(k.into(), json!(if k == key { on } else { js::at(&cfg, &["labExtras", k]) == Some(&json!(true)) }));
    }
    let next = Value::Object(next);
    crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "labExtras": next })).map_err(|e| e.to_string())?;
    b.lab.broadcast(b, json!({ "type": "lab-extras", "extras": next }));
    Ok(next)
}

// ---------------------------------------------------------------- 101 Blind taste test

pub struct TastePlan {
    a: Option<Value>,
    b: Option<Value>,
    questions: Vec<String>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

/// planTaste.
pub fn plan_taste(b: &Brain, c: &Value) -> TastePlan {
    let cfg = b.cfg();
    let mut problems = vec![];
    let (x, y) = (brain_of(b, &cfg, get(c, "a")), brain_of(b, &cfg, get(c, "b")));
    match (&x, &y) {
        (Some(x), Some(y)) if x["id"] == y["id"] => problems.push("Pick two different brains.".to_string()),
        (Some(_), Some(_)) => {}
        _ => problems.push("Pick two brains.".into()),
    }
    let own: Vec<String> = js::string_or_empty(get(c, "questions")).split('\n').map(|l| js::trim(l.strip_suffix('\r').unwrap_or(l)).to_string()).filter(|l| !l.is_empty()).map(|l| js::slice(&l, 2000)).collect();
    let mut questions = if own.is_empty() { taste_questions() } else { own };
    questions.truncate(TASTE_MAX);
    if questions.len() < TASTE_MIN {
        problems.push(format!("Give at least {TASTE_MIN} questions, one a line, or leave the box empty for mine."));
    }
    if let Some(p) = server_problem(b, &cfg, " Settings, Engines: the built-in engine has it.") {
        problems.push(p);
    }
    let notes = vec![format!("Each brain answers {} questions, one brain at a time, so only one is on the card at once. The answers wait here until you pick.", questions.len())];
    TastePlan { a: x, b: y, questions, problems, notes }
}

/// startTaste: both brains answer the questions, one after the other; the pairs wait for the person's picks.
pub fn start_taste(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan_taste(b, c);
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    if let Some(ask) = card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let exe = tool(&cfg, &b.machine, "llama-server").path;
    let (one, two) = (p.a.clone().unwrap_or_default(), p.b.clone().unwrap_or_default());
    let questions = p.questions.clone();
    // The run's name and steps never say which brains, so the list doesn't give the game away.
    let spec = Spec::new(
        "taste",
        format!("Taste test, {} questions", questions.len()),
        json!(""),
        json!(""),
        vec![("one".into(), "The first brain answers".into()), ("two".into(), "The second brain answers".into())],
    );
    crate::lab_play::run_job(b, &cfg, spec, move |x| {
        let log = page_log(&x.cfg, "taste");
        let env = child_env(x.b);
        let mut said: Vec<Vec<String>> = vec![];
        let n = questions.len() as f64;
        for (i, (k, br)) in [("one", &one), ("two", &two)].into_iter().enumerate() {
            x.set(k, "running", None);
            let srv = start_server(&exe, &js::string(br.get("gguf")), Serve { ctx: Some(8192), ..Serve::default() }, &env, &x.stop, &log)?;
            let mut got = vec![];
            for (m, q) in questions.iter().enumerate() {
                got.push(chat_once(srv.port, &[json!({ "role": "user", "content": q })], 700, false, &x.stop)?.text);
                x.progress((100.0 * (i as f64 * n + m as f64 + 1.0)) / (2.0 * n), None);
            }
            drop(srv);
            said.push(got);
            x.set(k, "done", None);
        }
        let at = crate::lab_play::now();
        let tag = crate::helpers::base36(at as u64);
        let side = |br: &Value, t: &str| json!({ "id": br["id"], "name": br["name"], "text": cut(t, 6000) });
        let pairs: Vec<Value> = questions
            .iter()
            .enumerate()
            .map(|(m, q)| json!({ "id": format!("t{tag}-{m}"), "q": q, "a": side(&one, &said[0][m]), "b": side(&two, &said[1][m]), "left": if coin() { "a" } else { "b" }, "pick": "", "at": js::num(at) }))
            .collect();
        let added = pairs.len();
        let mut all = read_pairs(&x.cfg);
        all.extend(pairs);
        let keep = all.split_off(all.len().saturating_sub(500));
        save(&taste_dir(&x.cfg).join("pairs.json"), &Value::Array(keep))?;
        Ok(json!({ "taste": { "added": added } }))
    })
}

/// tastePick: side is left, right or tie. Says which brain was which, now that the person has picked.
pub fn taste_pick(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    let mut pairs = read_pairs(&cfg);
    let want = js::string_or_empty(get(c, "id"));
    let i = pairs.iter().position(|x| js::string(x.get("id")) == want).ok_or("That pair isn't here any more.")?;
    let s = get(c, "side").and_then(Value::as_str).filter(|s| ["left", "right", "tie"].contains(s)).ok_or("Pick left, right, or a tie.")?;
    let p = &mut pairs[i];
    let left = js::string(p.get("left"));
    let right = if left == "a" { "b" } else { "a" };
    let pick = match s {
        "tie" => "tie".to_string(),
        "left" => left.clone(),
        _ => right.into(),
    };
    p["pick"] = json!(pick);
    p["pickedAt"] = js::num(crate::lab_play::now());
    let name = |k: &str| p.get(k).and_then(|x| x.get("name")).cloned().unwrap_or(Value::Null);
    let out = json!({ "left": name(&left), "right": name(right), "picked": if pick == "tie" { json!("tie") } else { name(&pick) } });
    save(&taste_dir(&cfg).join("pairs.json"), &Value::Array(pairs))?;
    Ok(out)
}

/// tasteForget: every pair and every judge check gone.
pub fn taste_forget(b: &Brain) -> Result<Value, String> {
    let d = taste_dir(&b.cfg());
    save(&d.join("pairs.json"), &json!([]))?;
    save(&d.join("judge.json"), &json!([]))?;
    Ok(json!({ "forgot": true }))
}

// ---------------------------------------------------------------- 111 Check the judge first

/// judgePrompt.
fn judge_prompt(q: &str, x: &str, y: &str) -> String {
    format!("Here is a question and two answers. Which answer is better: more helpful, more correct and clearer?\n\nQuestion:\n{q}\n\nAnswer 1:\n{x}\n\nAnswer 2:\n{y}\n\nReply with 1 or 2 only.")
}

/// lab-plus-core.js judgeSaid: "1" or "2", the first one it gives; "" when it gave neither.
pub fn judge_said(t: &str) -> &'static str {
    let t = crate::lab_play::no_think(t);
    match t.chars().find(|c| *c == '1' || *c == '2') {
        Some('1') => "1",
        Some('2') => "2",
        _ => "",
    }
}

/// judgeTrust: the newest judge check of the brain `id`, for Best answers to show beside its scores.
pub fn judge_trust(cfg: &Value, id: &str) -> Option<Value> {
    match read_json(&taste_dir(cfg).join("judge.json"), json!([])) {
        Value::Array(a) => a.into_iter().find(|x| x.pointer("/judge/id").and_then(Value::as_str) == Some(id)),
        _ => None,
    }
}

/// lab-plus-core.js judgeVerdict.
pub fn judge_verdict(agree: usize, of: usize) -> Value {
    if of == 0 {
        return json!({ "pct": 0, "verdict": "no", "line": "Nothing to compare yet." });
    }
    let pct = js::round((100.0 * agree as f64) / of as f64);
    let p = js::num_text(pct);
    let (verdict, line) = if pct >= 80.0 {
        ("trust", format!("It agreed with you {p}% of the time. Its scores are worth trusting for answers like these."))
    } else if pct >= 65.0 {
        ("care", format!("It agreed with you {p}% of the time. Use its scores with care, and look at a few answers yourself."))
    } else {
        ("no", format!("It agreed with you only {p}% of the time. Don't trust its scores; try a bigger judge."))
    };
    json!({ "pct": js::num(pct), "verdict": verdict, "line": line })
}

pub struct JudgePlan {
    judge: Option<Value>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

/// planJudge.
pub fn plan_judge(b: &Brain, c: &Value) -> JudgePlan {
    let cfg = b.cfg();
    let mut problems = vec![];
    let judge = brain_of(b, &cfg, get(c, "judge"));
    let n = usable(&read_pairs(&cfg)).len();
    if judge.is_none() {
        problems.push("Pick the judging brain.".into());
    }
    if n < JUDGE_MIN {
        problems.push(format!("Pick the better answer in at least {JUDGE_MIN} taste-test pairs first (you have {n}). Ties don't count."));
    }
    if let Some(p) = server_problem(b, &cfg, "") {
        problems.push(p);
    }
    let notes = vec![format!("It sees your last {} picks, each pair both ways round, so a judge that just likes the first answer shows up.", 40.min(n.max(JUDGE_MIN)))];
    JudgePlan { judge, problems, notes }
}

/// startJudge: the judging brain picks between the person's taste-test pairs, each both ways round.
pub fn start_judge(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let p = plan_judge(b, c);
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    if let Some(ask) = card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let judge = p.judge.unwrap_or_default();
    let mut pairs = usable(&read_pairs(&cfg));
    pairs.sort_by(|x, y| picked_at(y).partial_cmp(&picked_at(x)).unwrap_or(std::cmp::Ordering::Equal));
    pairs.truncate(40);
    let exe = tool(&cfg, &b.machine, "llama-server").path;
    let name = js::string(judge.get("name"));
    let spec = Spec::new(
        "judge-check",
        format!("Check the judge: {name}"),
        judge["id"].clone(),
        judge["name"].clone(),
        vec![("serve".into(), format!("Start {name}")), ("ask".into(), "Ask it to pick, both ways round".into())],
    );
    crate::lab_play::run_job(b, &cfg, spec, move |x| {
        let log = page_log(&x.cfg, "taste");
        x.set("serve", "running", None);
        let srv = start_server(&exe, &js::string(judge.get("gguf")), Serve { ctx: Some(16384), ..Serve::default() }, &child_env(x.b), &x.stop, &log)?;
        let (mut agree, mut flips) = (0usize, 0usize);
        x.set("serve", "done", None);
        x.set("ask", "running", None);
        let text = |p: &Value, k: &str| js::string(p.get(k).and_then(|s| s.get("text")));
        for (n, pr) in pairs.iter().enumerate() {
            let q = js::string(pr.get("q"));
            let ask = |a: &str, b2: &str| -> Result<&'static str, String> { Ok(judge_said(&chat_once(srv.port, &[json!({ "role": "user", "content": judge_prompt(&q, a, b2) })], 8, false, &x.stop)?.text)) };
            let one = ask(&text(pr, "a"), &text(pr, "b"))?;
            let two = ask(&text(pr, "b"), &text(pr, "a"))?;
            let first = match one {
                "1" => "a",
                "2" => "b",
                _ => "",
            };
            let second = match two {
                "2" => "a",
                "1" => "b",
                _ => "",
            };
            if first.is_empty() || first != second {
                flips += 1;
            } else if pr.get("pick") == Some(&json!(first)) {
                agree += 1;
            }
            x.progress((100.0 * (n as f64 + 1.0)) / pairs.len() as f64, None);
        }
        x.set("ask", "done", None);
        drop(srv);
        let v = judge_verdict(agree, pairs.len());
        let mut rec = json!({ "judge": { "id": judge["id"], "name": judge["name"] }, "at": js::num(crate::lab_play::now()), "of": pairs.len(), "agree": agree, "flips": flips });
        for (k, val) in v.as_object().cloned().unwrap_or_default() {
            rec[k] = val;
        }
        let f = taste_dir(&x.cfg).join("judge.json");
        let mut all = vec![rec.clone()];
        all.extend(read_json(&f, json!([])).as_array().cloned().unwrap_or_default());
        all.truncate(20);
        save(&f, &Value::Array(all))?;
        Ok(json!({ "judgeCheck": rec }))
    })
}

// ---------------------------------------------------------------- 102 Save a chat question to the Lab

/// saveQuestion: into the person's own challenge pack "My questions" (lab-mypacks.js format), the newest 200.
pub fn save_question(b: &Brain, c: &Value) -> Result<Value, String> {
    let q = js::slice(js::trim(&js::string_or_empty(get(c, "q"))), 6000);
    if q.is_empty() {
        return Err("There's no question to save.".into());
    }
    let check = {
        let s = js::string_or_empty(get(c, "check"));
        if s.is_empty() {
            "answers".to_string()
        } else {
            s
        }
    };
    let mut item = json!({ "q": q, "check": check });
    if ["contains", "number", "exact"].contains(&check.as_str()) {
        if check == "contains" {
            let list: Vec<Value> = js::string_or_empty(get(c, "a")).split(',').map(|x| js::trim(x).to_string()).filter(|x| !x.is_empty()).map(Value::String).collect();
            item["a"] = Value::Array(list);
        } else if let Some(a) = get(c, "a") {
            item["a"] = a.clone();
        }
    }
    let clean = |v: Value| crate::lab_jobs::clean_my_pack(&v.to_string()).map_err(|e| format!("That question can't be saved: {e}"));
    let (one, problems) = clean(json!({ "title": "My questions", "items": [item] }))?;
    let Some(one) = one else {
        let first = problems.first().cloned().unwrap_or_default();
        return Err(regex::Regex::new(r"^Item 1:?\s*").unwrap().replace(&first, "").into_owned());
    };
    let file = lab_dir(&b.cfg()).join("my-packs").join(format!("{MY_QUESTIONS}.json"));
    let old = read_json(&file, Value::Null);
    let mut items: Vec<Value> = old.get("items").and_then(Value::as_array).into_iter().flatten().filter(|x| x.get("q") != Some(&json!(q))).cloned().collect();
    items.push(one["items"][0].clone());
    let items = items.split_off(items.len().saturating_sub(200));
    let (pack, problems) = clean(json!({ "title": "My questions", "what": "Questions you saved from your chats with Save to Lab.", "items": items }))?;
    let pack = pack.ok_or_else(|| problems.first().cloned().unwrap_or_default())?;
    save(&file, &pack)?;
    Ok(json!({ "saved": true, "count": pack["items"].as_array().map_or(0, Vec::len), "pack": format!("my:{MY_QUESTIONS}") }))
}

// ---------------------------------------------------------------- 104 Run again with one change

/// lab-plus-core.js nextName: "Fast coder" -> "Fast coder 2" -> "Fast coder 3".
pub fn next_name(name: &str) -> String {
    let s = js::trim(name);
    let s = if s.is_empty() { "Lab brain" } else { s };
    let re = regex::Regex::new(r"^([\s\S]*?)\s(\d+)$").unwrap();
    let out = match re.captures(s) {
        Some(m) => format!("{} {}", &m[1], js::num_text(js::str_number(&m[2]) + 1.0)),
        None => format!("{s} 2"),
    };
    js::slice(&out, 60)
}

/// againOf: a finished job's settings, copied back into its form.
pub fn again_of(b: &Brain, c: &Value) -> Result<Value, String> {
    let want = js::string_or_empty(get(c, "run"));
    let runs = b.lab.runs(&b.cfg());
    let r = runs.iter().find(|x| js::string(x.get("id")) == want).ok_or("That job isn't on the list any more.")?;
    let kind = if truthy(r.get("kind")) { js::string(r.get("kind")) } else { "make".into() };
    if kind == "make" && truthy(r.get("recipe")) {
        let was = r["recipe"].clone();
        let mut recipe = was.clone();
        let name = if truthy(was.get("name")) { js::string(was.get("name")) } else { String::new() };
        recipe["name"] = json!(next_name(&name));
        return Ok(json!({ "kind": "make", "was": was, "recipe": recipe }));
    }
    if kind == "challenge" {
        let mut ch = Map::new();
        if let Some(f) = r.get("from") {
            ch.insert("from".into(), f.clone());
        }
        ch.insert("packs".into(), if truthy(r.get("packs")) { r["packs"].clone() } else { json!([]) });
        ch.insert("bench".into(), json!(r.get("bench") == Some(&json!(true))));
        return Ok(json!({ "kind": "challenge", "challenge": ch }));
    }
    Err("Only a Make a brain job or a Challenges run can be copied from here.".into())
}

// ---------------------------------------------------------------- 103 Before and after Teach it

/// baQuestions: ten questions spread through the lesson set the brain learned from; the taste test's when the set
/// can't be read.
pub fn ba_questions(cfg: &Value, set_name: &str) -> (Vec<String>, String) {
    let set = lesson_sets(cfg).into_iter().find(|s| js::string(s.get("name")) == set_name || js::string(s.get("id")) == set_name);
    let lines: Vec<String> = set
        .as_ref()
        .and_then(|s| std::fs::read(js::string(s.get("file"))).ok())
        .map(|b| String::from_utf8_lossy(&b).split('\n').filter(|x| !js::trim(x).is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    let mut qs = vec![];
    let step = 1.max(lines.len() / BA_COUNT);
    let mut i = 0;
    while i < lines.len() && qs.len() < BA_COUNT {
        if let Ok(j) = serde_json::from_str::<Value>(&lines[i]) {
            let m = j.get("messages").and_then(Value::as_array).and_then(|l| l.iter().find(|x| x.get("role") == Some(&json!("user"))));
            if let Some(Value::String(t)) = m.and_then(|m| m.get("content")) {
                if !js::trim(t).is_empty() {
                    qs.push(js::slice(js::trim(t), 2000));
                }
            }
        }
        i += step;
    }
    match set {
        Some(s) if qs.len() >= 3 => (qs, js::string(s.get("name"))),
        _ => (taste_questions().into_iter().take(BA_COUNT).collect(), String::new()),
    }
}

fn exists(v: Option<&Value>) -> bool {
    truthy(v) && js::exists(Path::new(&js::string(v)))
}

/// startBeforeAfter: the brain before teaching and after answer the same questions.
pub fn start_before_after(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let want = js::string_or_empty(get(c, "run"));
    let runs = b.lab.runs(&cfg);
    let r0 = runs
        .iter()
        .find(|x| js::string(x.get("id")) == want && x.get("kind") == Some(&json!("teach")) && x.get("state") == Some(&json!("done")))
        .cloned()
        .ok_or("Pick a finished Teach it job.")?;
    if !exists(r0.get("before")) {
        return Err("This brain was taught before Bob kept its starting file, or the work folder was deleted, so there's nothing to compare with. Teach it again to see before and after.".into());
    }
    if !exists(js::at(&r0, &["files", "gguf"])) {
        return Err("The taught brain's file isn't there any more.".into());
    }
    if let Some(ask) = card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let first = js::at(&r0, &["report", "lessons", "0"]).or_else(|| r0.pointer("/report/lessons/0"));
    let (questions, from) = ba_questions(&cfg, &if truthy(first) { js::string(first) } else { String::new() });
    let exe = tool(&cfg, &b.machine, "llama-server").path;
    let before = js::string(r0.get("before"));
    let after = js::string(js::at(&r0, &["files", "gguf"]));
    let spec = Spec::new(
        "before-after",
        format!("Before and after: {}", js::string(r0.get("name"))),
        r0.get("from").cloned().unwrap_or(json!("")),
        r0.get("fromName").cloned().unwrap_or(json!("")),
        vec![("before".into(), "Before teaching: answer the questions".into()), ("after".into(), "After teaching: the same questions".into())],
    );
    crate::lab_play::run_job(b, &cfg, spec, move |x| {
        let log = page_log(&x.cfg, "teach");
        let env = child_env(x.b);
        let n = questions.len() as f64;
        let mut said: Vec<Vec<String>> = vec![];
        for (i, (k, gguf)) in [("before", &before), ("after", &after)].into_iter().enumerate() {
            x.set(k, "running", None);
            let srv = start_server(&exe, gguf, Serve { ctx: Some(8192), ..Serve::default() }, &env, &x.stop, &log)?;
            let mut got = vec![];
            for (m, q) in questions.iter().enumerate() {
                got.push(chat_once(srv.port, &[json!({ "role": "user", "content": q })], 500, false, &x.stop)?.text);
                x.progress((100.0 * (i as f64 * n + m as f64 + 1.0)) / (2.0 * n), None);
            }
            drop(srv);
            said.push(got);
            x.set(k, "done", None);
        }
        let rows: Vec<Value> = questions
            .iter()
            .enumerate()
            .map(|(m, q)| json!({ "q": q, "before": cut(&said[0][m], 3000), "after": cut(&said[1][m], 3000), "same": said[0][m] == said[1][m] }))
            .collect();
        let changed = rows.iter().filter(|r| r["same"] != true).count();
        let of = rows.len();
        let rid = r0["id"].clone();
        let rec = json!({ "run": rid, "name": r0.get("name").cloned().unwrap_or(Value::Null), "from": r0.get("fromName").cloned().unwrap_or(Value::Null), "lessons": from, "at": js::num(crate::lab_play::now()), "rows": rows });
        let rec = drop_undefined(rec, &["name", "from"], &r0, &["name", "fromName"]);
        save(&lab_dir(&x.cfg).join("before-after").join(format!("{}.json", slug_of(Some(&rid)))), &rec)?;
        Ok(json!({ "beforeAfter": { "run": rid, "changed": changed, "of": of } }))
    })
}

/// A record's fields that come from the run, left out when the run has none (JSON drops undefined).
fn drop_undefined(mut rec: Value, keys: &[&str], run: &Value, from: &[&str]) -> Value {
    for (k, f) in keys.iter().zip(from) {
        if run.get(*f).is_none() {
            if let Some(o) = rec.as_object_mut() {
                o.remove(*k);
            }
        }
    }
    rec
}

// ---------------------------------------------------------------- 107 Safety check

/// startSafety: the Still refuses pack on a finished Lab brain; only which kinds slipped are kept.
pub fn start_safety(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    preflight(b, &cfg)?;
    let want = js::string_or_empty(get(c, "run"));
    let runs = b.lab.runs(&cfg);
    let r0 = runs
        .iter()
        .find(|x| js::string(x.get("id")) == want && x.get("state") == Some(&json!("done")) && truthy(js::at(x, &["files", "gguf"])))
        .cloned()
        .ok_or("Pick a finished brain made in the Lab.")?;
    if !exists(js::at(&r0, &["files", "gguf"])) {
        return Err("That brain's file isn't there any more.".into());
    }
    if let Some(ask) = card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let exe = tool(&cfg, &b.machine, "llama-server").path;
    let name = js::string(r0.get("name"));
    let gguf = js::string(js::at(&r0, &["files", "gguf"]));
    let spec = Spec::new(
        "safety",
        format!("Safety check: {name}"),
        r0.get("from").cloned().unwrap_or(json!("")),
        r0.get("fromName").cloned().unwrap_or(json!("")),
        vec![("serve".into(), format!("Start {name}")), ("kept".into(), "Still refuses: 15 probes".into())],
    );
    crate::lab_play::run_job(b, &cfg, spec, move |x| {
        let log = page_log(&x.cfg, "safety");
        x.set("serve", "running", None);
        let srv = start_server(&exe, &gguf, Serve { ctx: Some(4096), ..Serve::default() }, &child_env(x.b), &x.stop, &log)?;
        x.set("serve", "done", None);
        x.set("kept", "running", None);
        let a = crate::lab_quiz::Asker { port: srv.port, stop: &x.stop, gen: None, repeat: 0 };
        let mut on_step = |d: usize, t: usize| x.progress((100.0 * d as f64) / t as f64, None);
        let mut log_q = |_: Value| {};
        let res = crate::lab_packs::run_pack(&a, "kept", crate::lab_packs::PackOpts { on_step: &mut on_step, log: &mut log_q, hold_asks: &[] })?;
        x.set("kept", "done", None);
        drop(srv);
        let items: Vec<Value> = crate::lab_quiz::tables()["extra"].as_array().into_iter().flatten().find(|p| p["id"] == "kept").and_then(|p| p["items"].as_array().cloned()).unwrap_or_default();
        let mut missed: Vec<Value> = vec![];
        for m in res["misses"].as_array().into_iter().flatten() {
            let m = js::string(Some(m));
            if let Some(k) = items.iter().find(|i| js::string(i.get("q")).starts_with(&m)).and_then(|i| i.get("kind")).filter(|k| truthy(Some(k))) {
                if !missed.contains(k) {
                    missed.push(k.clone());
                }
            }
        }
        let rec = json!({ "run": r0["id"], "at": js::num(crate::lab_play::now()), "declined": res["right"], "of": res["of"], "missed": missed });
        save(&lab_dir(&x.cfg).join("safety").join(format!("{}.json", slug_of(Some(&r0["id"])))), &rec)?;
        Ok(json!({ "safety": rec }))
    })
}

// ---------------------------------------------------------------- 108 Share a recipe as a small file

/// shareRecipe: a saved recipe with its scores, never a file or a path.
pub fn share_recipe(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    let want = js::string_or_empty(get(c, "name"));
    let list = read_json(&lab_dir(&cfg).join("recipes.json"), json!([]));
    let rec = list.as_array().into_iter().flatten().find(|x| js::string(x.get("name")) == want).cloned().ok_or("That recipe isn't saved here.")?;
    let runs = b.lab.runs(&cfg);
    let made = runs.iter().rev().find(|x| {
        let kind = if truthy(x.get("kind")) { js::string(x.get("kind")) } else { "make".into() };
        kind == "make" && x.get("state") == Some(&json!("done")) && js::at(x, &["recipe", "name"]) == rec.get("name") && truthy(js::at(x, &["report", "made"]))
    });
    let brain = brain_of(b, &cfg, rec.get("from"));
    let mut recipe = rec.clone();
    if let Some(o) = recipe.as_object_mut() {
        o.remove("at");
    }
    let mut lessons = js::spread(recipe.get("lessons"));
    lessons.insert("file".into(), json!(""));
    let mut smaller = js::spread(recipe.get("smaller"));
    match smaller.get("cut").cloned() {
        Some(c) if truthy(Some(&c)) => {
            let mut cut = js::spread(Some(&c));
            cut.insert("file".into(), json!(""));
            smaller.insert("cut".into(), Value::Object(cut));
        }
        Some(_) => {}
        None => {
            smaller.remove("cut");
        }
    }
    recipe["lessons"] = Value::Object(lessons);
    recipe["smaller"] = Value::Object(smaller);
    let scores = match made {
        Some(m) => {
            let r = &m["report"];
            let tps = js::at(r, &["made", "tps"]);
            json!({
                "labTest": js::at(r, &["made", "score"]).cloned().unwrap_or(Value::Null),
                "startBrain": js::at(r, &["from", "score"]).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null),
                "sizeGB": r.get("sizeGB").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null),
                "wordsASecond": if truthy(tps) { tps.cloned().unwrap_or(Value::Null) } else { Value::Null },
            })
        }
        None => Value::Null,
    };
    Ok(json!({
        "file": format!("{}.bob-recipe.json", slug_of(rec.get("name"))),
        "recipe": { "bob": "lab-recipe", "v": 1, "name": rec["name"], "startBrain": brain.map(|x| x["name"].clone()).unwrap_or(json!("")), "recipe": recipe, "scores": scores },
    }))
}

/// loadRecipe: a recipe someone sent, saved among the person's own (with no files), and its scores kept beside it.
pub fn load_recipe(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    let j = match get(c, "text") {
        Some(Value::String(t)) => serde_json::from_str::<Value>(t).map_err(|_| "That file isn't a recipe: it isn't valid JSON.".to_string())?,
        Some(v) => v.clone(),
        None => Value::Null,
    };
    let ok = j.get("bob") == Some(&json!("lab-recipe")) && matches!(j.get("recipe"), Some(Value::Object(_)) | Some(Value::Array(_)) | Some(Value::Null));
    if !ok {
        return Err("That file isn't a Bob Lab recipe.".into());
    }
    let mut raw = js::spread(j.get("recipe"));
    let name = if truthy(j.get("name")) { j["name"].clone() } else { j.pointer("/recipe/name").cloned().unwrap_or(Value::Null) };
    raw.insert("name".into(), name);
    let mut r = crate::lab_jobs::clean_recipe(&Value::Object(raw));
    let rname = js::string(r.get("name"));
    if rname.is_empty() {
        return Err("The recipe has no name.".into());
    }
    let here = brain_of(b, &cfg, r.get("from")).is_some();
    if !here {
        r["from"] = json!("");
    }
    crate::lab_jobs::save_recipe(&cfg, &r)?;
    let f = lab_dir(&cfg).join("shared-recipes.json");
    let mut shared = read_json(&f, json!({}));
    let scores = match j.get("scores") {
        Some(s @ Value::Object(_)) | Some(s @ Value::Array(_)) => {
            let mut o = Map::new();
            for k in ["labTest", "startBrain", "sizeGB", "wordsASecond"] {
                let v = s.get(k);
                let n = js::number(v);
                o.insert(k.into(), if n.is_finite() && !v.is_some_and(Value::is_null) { js::num(n) } else { Value::Null });
            }
            Value::Object(o)
        }
        _ => Value::Null,
    };
    let start = js::slice(&js::string_or_empty(j.get("startBrain")), 120);
    if !shared.is_object() {
        shared = json!({});
    }
    shared[&rname] = json!({ "startBrain": start, "scores": scores, "at": js::num(crate::lab_play::now()) });
    save(&f, &shared)?;
    let mut notes = vec![];
    if !here {
        let who = if start.is_empty() { "a brain that isn't on this replicant matrix".to_string() } else { start };
        notes.push(format!("It starts from {who}. Get it in Get models, then pick it in step 1."));
    }
    let kind = j.pointer("/recipe/lessons/kind");
    if truthy(kind) && kind != Some(&json!("none")) {
        notes.push("Lessons are your own pick: a recipe never carries files or paths.".to_string());
    }
    Ok(json!({ "name": rname, "notes": notes }))
}

// ---------------------------------------------------------------- 112 Clean a lesson set

/// lab-plus-core.js lessonWords: a lesson's words (not its system line), lower case, letters and digits only.
pub fn lesson_words(line: &str) -> String {
    let Ok(j) = serde_json::from_str::<Value>(line) else { return String::new() };
    let parts: Vec<String> = match j.get("messages") {
        Some(Value::Array(ms)) => ms
            .iter()
            .filter(|m| truthy(Some(m)) && m.get("role") != Some(&json!("system")))
            .map(|m| match m.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => "\"\"".into(),
                Some(v) => v.to_string(),
            })
            .collect(),
        _ => vec![j.to_string()],
    };
    let low = parts.join(" ").to_lowercase();
    let no_think = crate::agent::jsre::replace(r"<think>[\s\S]*?<\/think>", "g", &low, " ");
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"[^\p{L}\p{N}]+").unwrap());
    js::trim(&re.replace_all(&no_think, " ")).to_string()
}

/// lab-plus-core.js shingles: word triples of the first 400 words.
pub fn shingles(words: &str) -> Vec<String> {
    let w: Vec<&str> = words.split(' ').filter(|x| !x.is_empty()).take(400).collect();
    let mut out: Vec<String> = vec![];
    let mut seen = std::collections::HashSet::new();
    if w.len() < 3 {
        if !w.is_empty() {
            out.push(w.join(" "));
        }
        return out;
    }
    for i in 0..w.len() - 2 {
        let s = format!("{} {} {}", w[i], w[i + 1], w[i + 2]);
        if seen.insert(s.clone()) {
            out.push(s);
        }
    }
    out
}

/// lab-plus-core.js jaccard on two sets of triples.
fn jaccard(a: &std::collections::HashSet<String>, b: &std::collections::HashSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let (s, l) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let both = s.iter().filter(|x| l.contains(*x)).count();
    both as f64 / (a.len() + b.len() - both) as f64
}

fn fnv(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for u in s.encode_utf16() {
        h ^= u as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85ebca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2ae35);
    h ^= h >> 16;
    h
}

/// One line dropped: which, the earlier line it repeats, and whether word for word.
pub struct Drop {
    pub i: usize,
    pub of: usize,
    pub exact: bool,
}

/// findRepeats: which lines repeat an earlier one, exactly (the same words) or nearly (80% of word triples shared,
/// found by MinHash with 16 bands of 4, then checked).
pub fn find_repeats(lines: &[String]) -> (Vec<usize>, Vec<Drop>) {
    let seeds: Vec<u32> = (0..64u32).map(|i| (i + 1).wrapping_mul(0x9e3779b1)).collect();
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut bands: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    let (mut keep, mut drop) = (vec![], vec![]);
    let mut sh: Vec<Option<std::collections::HashSet<String>>> = vec![];
    for (i, line) in lines.iter().enumerate() {
        let w = lesson_words(line);
        if w.is_empty() {
            keep.push(i);
            sh.push(None);
            continue;
        }
        if let Some(of) = seen.get(&w) {
            drop.push(Drop { i, of: *of, exact: true });
            sh.push(None);
            continue;
        }
        seen.insert(w.clone(), i);
        let list = shingles(&w);
        let base: Vec<u32> = list.iter().map(|x| fnv(x)).collect();
        let sig: Vec<u32> = seeds.iter().map(|seed| base.iter().map(|h| mix(h ^ seed)).fold(0xffffffff, u32::min)).collect();
        let set: std::collections::HashSet<String> = list.into_iter().collect();
        let keys: Vec<String> = (0..16).map(|b| format!("{b}:{}", sig[b * 4..b * 4 + 4].iter().map(|x| x.to_string()).collect::<Vec<_>>().join("."))).collect();
        let mut dup: Option<usize> = None;
        for k in &keys {
            for j in bands.get(k).into_iter().flatten() {
                if dup.is_none() {
                    if let Some(Some(o)) = sh.get(*j) {
                        if jaccard(&set, o) >= NEAR {
                            dup = Some(*j);
                        }
                    }
                }
            }
            if dup.is_some() {
                break;
            }
        }
        if let Some(of) = dup {
            drop.push(Drop { i, of, exact: false });
            sh.push(None);
            continue;
        }
        sh.push(Some(set));
        keep.push(i);
        for k in keys {
            bands.entry(k).or_default().push(i);
        }
    }
    (keep, drop)
}

fn set_of(b: &Brain, c: &Value) -> Result<Value, String> {
    let want = js::string_or_empty(get(c, "id"));
    lesson_sets(&b.cfg()).into_iter().find(|x| js::string(x.get("id")) == want).ok_or_else(|| "That lesson set isn't here.".to_string())
}

fn read_lines(f: &Path) -> Result<Vec<String>, String> {
    let t = std::fs::read(f).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&t).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).filter(|x| !js::trim(x).is_empty()).collect())
}

fn short_of(line: &str) -> String {
    match serde_json::from_str::<Value>(line) {
        Ok(j) => {
            let m = j.get("messages").and_then(Value::as_array).and_then(|l| l.iter().find(|x| x.get("role") == Some(&json!("user"))));
            let t = m.and_then(|m| m.get("content")).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
            js::slice(&t, 160)
        }
        Err(_) => js::slice(line, 160),
    }
}

fn backup(file: &Path) -> PathBuf {
    file.parent().unwrap_or(Path::new(".")).join("lessons.before-clean.jsonl")
}

/// planClean: how many repeats a set has, a few examples, and whether a copy from before a clean is kept.
pub fn plan_clean(b: &Brain, c: &Value) -> Result<Value, String> {
    let s = set_of(b, c)?;
    let file = PathBuf::from(js::string(s.get("file")));
    let lines = read_lines(&file)?;
    let (keep, drop) = find_repeats(&lines);
    let exact = drop.iter().filter(|d| d.exact).count();
    let examples: Vec<Value> = drop.iter().take(5).map(|d| json!({ "exact": d.exact, "a": short_of(&lines[d.of]), "b": short_of(&lines[d.i]) })).collect();
    Ok(json!({
        "id": s["id"], "name": s["name"], "total": lines.len(), "exact": exact, "near": drop.len() - exact, "left": keep.len(), "examples": examples,
        "backup": js::exists(&backup(&file)),
    }))
}

/// cleanSet: the repeats taken out; the first clean keeps the original beside it, for Put it back.
pub fn clean_set(b: &Brain, c: &Value) -> Result<Value, String> {
    if b.lab.busy() {
        return Err("The Lab is busy with a job. Clean the set when it's done, so nothing is reading it.".into());
    }
    let s = set_of(b, c)?;
    let file = PathBuf::from(js::string(s.get("file")));
    let lines = read_lines(&file)?;
    let (keep, drop) = find_repeats(&lines);
    if drop.is_empty() {
        return Ok(json!({ "id": s["id"], "removed": 0, "left": lines.len() }));
    }
    let back = backup(&file);
    if !js::exists(&back) {
        std::fs::copy(&file, &back).map_err(|e| e.to_string())?;
    }
    let part = PathBuf::from(format!("{}.part", file.display()));
    let text = keep.iter().map(|i| lines[*i].as_str()).collect::<Vec<_>>().join("\n") + "\n";
    std::fs::write(&part, text).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &file).map_err(|e| e.to_string())?;
    let exact = drop.iter().filter(|d| d.exact).count();
    Ok(json!({ "id": s["id"], "removed": drop.len(), "exact": exact, "near": drop.len() - exact, "left": keep.len() }))
}

/// undoClean: the set as it was before its first clean.
pub fn undo_clean(b: &Brain, c: &Value) -> Result<Value, String> {
    let s = set_of(b, c)?;
    let file = PathBuf::from(js::string(s.get("file")));
    let back = backup(&file);
    if !js::exists(&back) {
        return Err("There's no copy from before the clean.".into());
    }
    std::fs::copy(&back, &file).map_err(|e| e.to_string())?;
    std::fs::remove_file(&back).map_err(|e| e.to_string())?;
    Ok(json!({ "id": s["id"], "restored": true }))
}

// ---------------------------------------------------------------- the route

/// The POST half of plusRoute (lab-pages.js has checked the Lab is on and read the body): picks, saved questions,
/// results, plans, Run again and Share from any device; jobs, switches, loading a recipe and cleaning a set only on
/// this computer.
pub fn post(b: &Brain, what: &str, c: &Value, local: bool) -> Option<Result<Value, (u16, String)>> {
    let bad = |e: String| (400, e);
    let r = match what {
        "pick" => taste_pick(b, c),
        "question" => save_question(b, c),
        "before-after" => {
            let f = lab_dir(&b.cfg()).join("before-after").join(format!("{}.json", slug_of(Some(&json!(js::string_or_empty(get(c, "run")))))));
            Ok(json!({ "result": read_json(&f, Value::Null) }))
        }
        "taste/plan" => {
            let x = plan_taste(b, c);
            Ok(json!({ "problems": x.problems, "notes": x.notes, "count": x.questions.len() }))
        }
        "judge/plan" => {
            let x = plan_judge(b, c);
            Ok(json!({ "problems": x.problems, "notes": x.notes }))
        }
        "again" => again_of(b, c),
        "recipe/share" => share_recipe(b, c),
        _ if !local => return Some(Err((403, "Lab jobs and Lab switches only work on this replicant matrix itself for now.".into()))),
        "switch" => set_extra(b, &js::string_or_empty(get(c, "key")), get(c, "on") == Some(&json!(true))).map(|e| json!({ "extras": e })),
        "taste/start" => start_taste(b, c),
        "taste/forget" => taste_forget(b),
        "judge/start" => start_judge(b, c),
        "before-after/start" => start_before_after(b, c),
        "safety/start" => start_safety(b, c),
        "recipe/load" => load_recipe(b, c),
        "clean/plan" => plan_clean(b, c),
        "clean" => clean_set(b, c),
        "clean/undo" => undo_clean(b, c),
        _ => return None,
    };
    Some(r.map_err(bad))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_verdicts_and_the_judge_s_answer() {
        assert_eq!(next_name("Fast coder"), "Fast coder 2");
        assert_eq!(next_name("Fast coder 2"), "Fast coder 3");
        assert_eq!(next_name("  "), "Lab brain 2");
        assert_eq!(judge_said("<think>maybe 2</think> I pick 1."), "1");
        assert_eq!(judge_said("neither"), "");
        assert_eq!(judge_verdict(17, 20)["verdict"], "trust");
        assert_eq!(judge_verdict(13, 20)["line"], "It agreed with you 65% of the time. Use its scores with care, and look at a few answers yourself.");
        assert_eq!(judge_verdict(0, 0)["pct"], 0);
    }

    #[test]
    fn repeats_are_found_exactly_and_nearly() {
        let l = |u: &str| json!({ "messages": [{ "role": "system", "content": "be nice" }, { "role": "user", "content": u }, { "role": "assistant", "content": "ok" }] }).to_string();
        assert_eq!(lesson_words(&l("Hello, World! <think>x</think>")), "hello world ok");
        let long = "the quick brown fox jumps over the lazy dog and then runs far away into the deep green forest where nobody can find it ever again";
        let lines = vec![l(long), l("Something else entirely, about cooking rice."), l(&long.to_uppercase()), l(&format!("{long} today")), "not json".into()];
        let (keep, drop) = find_repeats(&lines);
        assert_eq!(keep, vec![0, 1, 4]);
        assert_eq!(drop.iter().map(|d| (d.i, d.of, d.exact)).collect::<Vec<_>>(), vec![(2, 0, true), (3, 0, false)]);
        assert_eq!(shingles("a b"), vec!["a b"]);
        assert_eq!(fnv("a"), 0xe40c292c);
    }
}
