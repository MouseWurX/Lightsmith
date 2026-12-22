// Lab 2c, the lesson builder: lessons from the owner's own files, written with a teacher brain on this computer. Ports
// lab-lesson-jobs.js startBuild and goBuild and lab-build.js (gatherIdeas, pickSample, makeLessons, build). The files
// are read with the survey's readers (lab_survey.rs), and the teacher sees the same stand-in front desk as the lesson
// writer (lab_write.rs Kit), so the owner's real chats, notes and names never reach it.
//
// POST /api/lab/build (the whole set) and POST /api/lab/build/sample (the twelve sample lessons of stage B), group
// "lab-jobs", on this computer only. Three lesson kinds, each the lesson's own skill ("job"):
//   material: the teacher writes questions a person would ask about a passage; the assistant answers with the passage
//             in front of it (a read_file call whose result is the passage).
//   voice:    the owner's passage IS the answer; the teacher writes the request that would have produced it.
//   chats:    an exchange from a chat log; the other assistant's answer re-said in the assistant's voice (or kept).
// Held-back passages (keys, passwords, addresses) never reach the teacher. Resumable: lessons in the file are kept.
//
// Divergences, on purpose: the same as lab_write.rs (streamed requests with a connect time limit only, a thread of the
// brain instead of its own process).

use crate::js::{self, get, truthy};
use crate::lab_jobs::{body, lesson_card, not_local, read_jsonl, write_json};
use crate::lab_plans::{form_of, plan_build, BuildPlan};
use crate::lab_play::{reply, run_job, Ctx, Spec};
use crate::lab_run::{card_check, child_env, dir_log, start_server, Log, Serve};
use crate::lab_survey::{expand_items, fingerprint, held_back, office_for, read_file, words};
use crate::lab_view::tool;
use crate::lab_write::{even, h, json_array, lesson_checks, no_think, teacher_chat, Kit};
use crate::lab_cut::{Signal, STOPPED};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

/// How many sample lessons stage B makes.
pub const SAMPLE_COUNT: usize = 12;
/// Lessons one passage can give (lab-build-scan.js PER_PASSAGE.material).
const PER_PASSAGE_MATERIAL: usize = 2;
const STYLES: [&str; 7] = ["short and casual", "polite and detailed", "very brief, a few words", "a bit frustrated", "curious, asking why", "in a hurry", "chatty, with some context first"];

/// One thing the files can give: a passage for material or voice, or an exchange for chats.
#[derive(Clone, Debug)]
pub struct Idea {
    pub key: String,
    pub kind: &'static str,
    pub skill: String,
    pub name: String,
    pub at: usize,
    pub text: String,
    pub user: String,
    pub assistant: String,
    pub up: bool,
}

/// gatherIdeas: everything the files can give as ideas, held-back and duplicate passages left out (and counted).
/// Gives (ideas, the files' records, held, dupes).
pub fn gather_ideas(b: &Brain, job: &Value, user: &str, stop: &Signal) -> Result<(Vec<Idea>, Vec<Value>, usize, usize), String> {
    let cfg = b.cfg();
    let office = office_for(&cfg, &b.machine);
    let fb = job.get("feedback").cloned().unwrap_or(json!({}));
    let drop: Vec<String> = js::concat_list(get(&fb, "dropFiles")).iter().map(|x| js::string(Some(x))).collect();
    let kinds: Vec<String> = js::concat_list(get(job, "kinds")).iter().map(|x| js::string(Some(x))).filter(|k| ["material", "voice", "chats"].contains(&k.as_str())).collect();
    let items: Vec<(String, String)> = job["items"].as_array().into_iter().flatten().map(|i| (js::string(i.get("path")), js::string(i.get("skill")))).collect();
    let (mut ideas, mut files) = (vec![], vec![]);
    let (mut held, mut dupes) = (0usize, 0usize);
    let mut seen: std::collections::HashSet<String> = Default::default();
    for it in expand_items(&items).0 {
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let r = read_file(b, &it.path, office.as_ref());
        let skill = js::slice(if it.skill.is_empty() { "my files" } else { &it.skill }, 40);
        let not_kinds: Vec<String> = js::concat_list(fb.get("notKinds").and_then(|n| n.get(&r.name))).iter().map(|x| js::string(Some(x))).collect();
        let mut rec = json!({ "name": r.name, "path": js::ps(&it.path), "kind": r.kind, "skill": skill, "passages": 0, "exchanges": 0, "held": 0, "skipped": r.skipped.clone().unwrap_or_default() });
        let dropped = drop.contains(&r.name);
        if r.skipped.is_some() || dropped {
            if dropped {
                rec["skipped"] = json!("left out by you");
            }
            files.push(rec);
            continue;
        }
        let bump = |rec: &mut Value, k: &str| rec[k] = json!(rec[k].as_u64().unwrap_or(0) + 1);
        for p in &r.passages {
            let fp = fingerprint(&p.text);
            if !seen.insert(fp.clone()) {
                dupes += 1;
                continue;
            }
            if !held_back(&p.text, user).is_empty() {
                held += 1;
                bump(&mut rec, "held");
                continue;
            }
            bump(&mut rec, "passages");
            for k in ["material", "voice"] {
                if kinds.iter().any(|x| x == k) && !not_kinds.iter().any(|x| x == k) && (k != "voice" || p.prose != Some(false)) {
                    ideas.push(Idea { key: format!("{k}:{fp}"), kind: k, skill: skill.clone(), name: r.name.clone(), at: p.at, text: p.text.clone(), user: String::new(), assistant: String::new(), up: false });
                }
            }
        }
        for e in &r.exchanges {
            let both = format!("{}\n{}", e.user, e.assistant);
            let fp = fingerprint(&both);
            if !seen.insert(fp.clone()) {
                dupes += 1;
                continue;
            }
            if !held_back(&both, user).is_empty() {
                held += 1;
                bump(&mut rec, "held");
                continue;
            }
            bump(&mut rec, "exchanges");
            if kinds.iter().any(|x| x == "chats") && !not_kinds.iter().any(|x| x == "chats") {
                ideas.push(Idea { key: format!("chats:{fp}"), kind: "chats", skill: skill.clone(), name: r.name.clone(), at: 0, text: String::new(), user: e.user.clone(), assistant: e.assistant.clone(), up: e.up });
            }
        }
        files.push(rec);
    }
    // A mixed order that stays the same between runs; thumbs-up exchanges first among the chats.
    ideas.sort_by_cached_key(|i| (!i.up, h(&i.key)));
    Ok((ideas, files, held, dupes))
}

/// pickSample: SAMPLE_COUNT ideas spread evenly over the kinds that have any, in the order the kinds first come.
pub fn pick_sample(ideas: &[Idea], n: usize) -> Vec<Idea> {
    let mut by: Vec<(&str, std::collections::VecDeque<Idea>)> = vec![];
    for i in ideas {
        match by.iter_mut().find(|(k, _)| *k == i.kind) {
            Some((_, a)) => a.push_back(i.clone()),
            None => by.push((i.kind, std::collections::VecDeque::from([i.clone()]))),
        }
    }
    let mut out = vec![];
    while out.len() < n && by.iter().any(|(_, a)| !a.is_empty()) {
        for (_, a) in by.iter_mut() {
            if out.len() >= n {
                break;
            }
            if let Some(x) = a.pop_front() {
                out.push(x);
            }
        }
    }
    out
}

fn with_thought(mut m: Value, thought: &str) -> Value {
    if !thought.is_empty() {
        m["reasoning_content"] = json!(thought);
    }
    m
}

/// makeLessons: one idea into lessons ([] when the teacher gave nothing usable). A lesson = { idea, job, kind, think,
/// source: { name, at }, messages }.
pub fn make_lessons(idea: &Idea, port: u16, kit: &Kit, think: bool, resay: bool, style: &str, bad: bool, stop: &Signal) -> Result<Vec<Value>, String> {
    let src = json!({ "name": idea.name, "at": idea.at });
    let lesson = |key: &str, kind: &str, think: bool, msgs: Value| json!({ "idea": key, "job": idea.skill, "kind": kind, "think": think, "source": src, "messages": msgs });
    let user_msg = |t: &str| json!({ "role": "user", "content": t });
    match idea.kind {
        "voice" => {
            let ask = format!("Below is a text someone wrote themselves. Write the ONE message they would have typed to their desktop AI assistant to get exactly this written: say what it is, who it's for and the tone they want, in their own casual words, without quoting the text. Make it {style}. Reply with only the message.\n\n---\n{}", js::slice(&idea.text, 6000));
            let m = teacher_chat(port, &[user_msg(&ask)], &[], false, 300, 0.9, stop)?;
            let req = no_think(&m.content);
            if req.is_empty() || words(&req) < 3 || js::len16(&req) > 800 {
                return Ok(vec![]);
            }
            Ok(vec![lesson(&idea.key, "voice", false, json!([user_msg(&req), { "role": "assistant", "content": idea.text }]))])
        }
        "chats" => {
            if !resay {
                return Ok(vec![lesson(&idea.key, "chats", false, json!([user_msg(&idea.user), { "role": "assistant", "content": idea.assistant }]))]);
            }
            let (sys, _) = kit.turn(&[])?;
            let sys = format!("{sys}\n\nAnother assistant answered the next message like this:\n<<<\n{}\n>>>\nAnswer the message yourself, as Bob: keep every fact, step and piece of code from that answer, drop anything that only made sense for the other assistant (its name, its tools, its limits), and say it in your own voice. No preamble about the other answer.", js::slice(&idea.assistant, 8000));
            let m = teacher_chat(port, &[json!({ "role": "system", "content": sys }), user_msg(&idea.user)], &[], think, if think { 6000 } else { 2500 }, 0.7, stop)?;
            let ans = no_think(&m.content);
            if ans.is_empty() || words(&ans) < 3 {
                return Ok(vec![]);
            }
            let thought = js::trim(&m.reasoning).to_string();
            Ok(vec![lesson(&idea.key, "chats", think, json!([user_msg(&idea.user), with_thought(json!({ "role": "assistant", "content": ans }), &thought)]))])
        }
        _ => {
            let where_ = format!("Documents/{}", idea.name);
            let ask = format!(
                "Below is a passage from a file called \"{}\" that belongs to the person. Write {PER_PASSAGE_MATERIAL} different messages they might type to their desktop AI assistant that can be answered from this passage (ask about what it says, or ask to turn it into something: a checklist, a summary, a plan, a reply). Make them {style}, in the person's own words, as if they remember roughly what's in the file but not the details.{} Use no names. Reply with only a JSON array of strings.\n\n---\n{}",
                idea.name,
                if bad { " Do not ask about the passage's first lines; pick another angle." } else { "" },
                js::slice(&idea.text, 6000)
            );
            let q = teacher_chat(port, &[user_msg(&ask)], &[], false, 600, 1.0, stop)?;
            let questions: Vec<String> = json_array(&no_think(&q.content)).unwrap_or_default().into_iter().filter_map(|x| x.as_str().filter(|s| !js::trim(s).is_empty()).map(str::to_string)).take(PER_PASSAGE_MATERIAL).collect();
            let mut out = vec![];
            for question in questions {
                let loaded = kit.guess_groups(&question);
                let (sys, tools) = kit.turn(&loaded)?;
                let id = format!("call_{}", &h(&format!("{}{question}", idea.key))[..8]);
                let call = json!({ "id": id, "type": "function", "function": { "name": "read_file", "arguments": json!({ "path": where_ }).to_string() } });
                let msgs = vec![user_msg(&question), json!({ "role": "assistant", "content": "", "tool_calls": [call] }), json!({ "role": "tool", "tool_call_id": id, "name": "read_file", "content": format!("{where_} (part 1 of 1):\n{}", idea.text) })];
                let mut ask = vec![json!({ "role": "system", "content": sys })];
                ask.extend(msgs.iter().cloned());
                let m = match teacher_chat(port, &ask, &tools, think, if think { 6000 } else { 2500 }, 0.7, stop) {
                    Ok(m) => m,
                    Err(_) if stop.aborted() => return Err(STOPPED.into()),
                    Err(_) => continue,
                };
                // It wanted another tool: not a clean lesson, skip it.
                if !m.calls.is_empty() {
                    continue;
                }
                let ans = no_think(&m.content);
                if ans.is_empty() || words(&ans) < 3 {
                    continue;
                }
                let thought = js::trim(&m.reasoning).to_string();
                let mut all = msgs;
                all.push(with_thought(json!({ "role": "assistant", "content": ans }), &thought));
                out.push(lesson(&format!("{}:{}", idea.key, &h(&question)[..6]), "material", think, Value::Array(all)));
            }
            Ok(out)
        }
    }
}

/// What build gives: the lessons in the file, the held-back and duplicate passages.
pub struct Built {
    pub n: usize,
    pub held: usize,
    pub dupes: usize,
}

/// build: lessons.jsonl (or sample.jsonl) under the set's folder, sources.json beside it; resumable by idea key.
pub fn build(b: &Brain, job: &Value, dir: &Path, sample: bool, port: u16, kit: &Kit, user: &str, stop: &Signal, on_progress: &mut dyn FnMut(usize, usize)) -> Result<Built, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let out = dir.join(if sample { "sample.jsonl" } else { "lessons.jsonl" });
    let (ideas, files, held, dupes) = gather_ideas(b, job, user, stop)?;
    let shown: Vec<Value> = files
        .into_iter()
        .map(|mut f| {
            if let Some(o) = f.as_object_mut() {
                o.shift_remove("path");
            }
            f
        })
        .collect();
    let sources = json!({ "at": js::iso_time(js::now_ms()), "files": shown, "held": held, "dupes": dupes });
    std::fs::write(dir.join("sources.json"), crate::saving::spaced(&sources, 1)).map_err(|e| e.to_string())?;
    if sample {
        let _ = std::fs::remove_file(&out);
    }
    let have = read_jsonl(&out);
    let done: Vec<String> = have.iter().map(|l| js::string(l.get("idea")).split(':').take(2).collect::<Vec<_>>().join(":")).collect();
    let bad: Vec<String> = js::concat_list(job.pointer("/feedback/badIdeas")).iter().map(|x| js::string(Some(x))).collect();
    let target = if sample {
        SAMPLE_COUNT.min(ideas.len())
    } else {
        let c = js::number(job.get("count"));
        let c = if c > 0.0 && c.is_finite() { c as usize } else { ideas.len() };
        c.min(ideas.len() * PER_PASSAGE_MATERIAL)
    };
    let queue: Vec<Idea> = if sample { pick_sample(&ideas, SAMPLE_COUNT) } else { ideas.clone() }.into_iter().filter(|i| !done.contains(&i.key)).collect();
    let mut n = have.len();
    on_progress(n, target);
    let think_mode = js::string(job.get("think"));
    let resay = job.get("resay") != Some(&json!(false));
    for (i, idea) in queue.iter().enumerate() {
        if n >= target {
            break;
        }
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let think = idea.kind != "voice" && (think_mode == "on" || (think_mode == "half" && even(&idea.key)));
        let lessons = match make_lessons(idea, port, kit, think, resay, STYLES[i % STYLES.len()], bad.contains(&idea.key), stop) {
            Ok(l) => l,
            Err(_) if stop.aborted() => return Err(STOPPED.into()),
            Err(_) => vec![],
        };
        if lessons.is_empty() {
            continue;
        }
        let mut o = std::fs::OpenOptions::new().create(true).append(true).open(&out).map_err(|e| e.to_string())?;
        for l in &lessons {
            o.write_all(format!("{l}\n").as_bytes()).map_err(|e| e.to_string())?;
        }
        n += lessons.len();
        on_progress(n, target);
    }
    Ok(Built { n, held, dupes })
}

// ---------------------------------------------------------------- the job (lab-lesson-jobs.js startBuild, goBuild)

/// startBuild: the checks, the plan, Bob's own brain off the card (asked first), build.json, then the job.
pub(crate) fn start_build(b: &Brain, x: &Value, unload: bool, sample: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    lesson_checks(b, &cfg)?;
    let p = plan_build(&cfg, &b.machine, x);
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let teacher = p.teacher.clone().unwrap_or(json!({}));
    let tname = js::string_or_empty(teacher.get("name"));
    std::fs::create_dir_all(&p.dir).map_err(|e| e.to_string())?;
    let old = js::read_json_strict(&p.dir.join("build.json")).unwrap_or(json!({}));
    let old_done = get(&old, "done") == Some(&json!(true));
    let mut rec = p.build.clone();
    rec["teacherName"] = json!(tname);
    rec["at"] = js::num(crate::lab_play::now());
    rec["done"] = json!(if old_done && !sample { false } else { old_done });
    rec["written"] = match get(&old, "written").filter(|w| truthy(Some(w))) {
        Some(w) => w.clone(),
        None => json!(0),
    };
    write_json(&p.dir.join("build.json"), &rec).map_err(|e| e.to_string())?;
    let count = js::number(p.build.get("count"));
    let label = if sample { format!("Make {SAMPLE_COUNT} sample lessons from your files") } else { format!("Build {count} lessons from your files") };
    let steps = vec![("teacher".to_string(), format!("Start {tname} as the teacher")), ("build".to_string(), label)];
    let mut spec = Spec::new(if sample { "sample" } else { "build" }, p.name.clone(), teacher.get("id").cloned().unwrap_or(Value::Null), json!(tname), steps);
    spec.stopped = "You stopped it. The lessons made so far are kept; start it again with the same name to carry on.".into();
    let (slug, build) = (p.slug.clone(), p.build.clone());
    let started = run_job(b, &cfg, spec, move |x| go_build(x, p, teacher, sample))?;
    let id = js::string(started.pointer("/started/id"));
    b.lab.update(&cfg, &id, |r| {
        r["slug"] = json!(slug);
        r["build"] = build;
    });
    Ok(started)
}

fn go_build(x: &Ctx, p: BuildPlan, teacher: Value, sample: bool) -> Result<Value, String> {
    let log_fn = dir_log(p.dir.clone());
    let log: Log = &log_fn;
    let res = build_work(x, &p, &teacher, sample, log);
    if let Err(e) = &res {
        log(&format!("failed: {e}"));
    }
    res
}

fn build_work(x: &Ctx, p: &BuildPlan, teacher: &Value, sample: bool, log: Log) -> Result<Value, String> {
    let b = x.b;
    let tname = js::string_or_empty(teacher.get("name"));
    x.set("teacher", "running", None);
    let exe = tool(&x.cfg, &b.machine, "llama-server").path;
    let mut srv = start_server(&exe, &js::string_or_empty(teacher.get("gguf")), Serve { ctx: Some(16384), ..Serve::default() }, &child_env(b), &x.stop, log)?;
    x.set("teacher", "done", None);
    x.set("build", "running", None);
    let t0 = crate::lab_play::now();
    let kit = Kit::new(b, &crate::lab_write::teacher_label(teacher))?;
    let user = crate::lab_export::user_name(&b.machine);
    let word = if sample { "Sample" } else { "Build" };
    let res = build(b, &p.build, &p.dir, sample, srv.port, &kit, &user, &x.stop, &mut |d, total| {
        let pc = if total > 0 { 100.0 * d as f64 / total as f64 } else { 0.0 };
        x.progress(pc, Some(&format!("{word} {total} lessons: {d} made")));
    });
    srv.stop();
    drop(kit);
    let res = res?;
    let n = res.n;
    if n == 0 {
        return Err(format!("{tname} didn't make any lessons Bob could use from these files. Check the survey: were any passages left after the held-back ones and the skipped files?"));
    }
    x.set("build", "done", None);
    if !sample {
        let file = p.dir.join("build.json");
        let mut rec = js::read_json_strict(&file).filter(Value::is_object).unwrap_or(json!({}));
        rec["done"] = json!(true);
        rec["written"] = json!(n);
        rec["at"] = js::num(crate::lab_play::now());
        write_json(&file, &rec).map_err(|e| e.to_string())?;
    }
    let count = js::number(p.build.get("count"));
    let lessons_file = if sample { p.dir.join("sample.jsonl") } else { p.out.clone() };
    let mut report = json!({
        "lessons": n, "of": if sample { json!(SAMPLE_COUNT) } else { js::num(count) }, "skills": p.skills,
        "minutes": js::round((crate::lab_play::now() - t0) / 60000.0), "held": res.held, "dupes": res.dupes, "sample": sample,
    });
    if sample {
        let cards = read_jsonl(&lessons_file).iter().map(lesson_card).collect::<Result<Vec<_>, _>>()?;
        report["cards"] = json!(cards);
    }
    let notes = if !sample && (n as f64) < count {
        let held = if res.held > 0 { format!(" ({} passages held back)", res.held) } else { String::new() };
        Some(json!([format!("Your files gave {n} lessons of the {count} asked for{held}. Add more files, or start it again with the same name after adding them.")]))
    } else {
        None
    };
    let shown = b.machine.path_text(&lessons_file);
    b.lab.update(&x.cfg, &x.id, |r| {
        r["files"] = json!({ "lessons": shown });
        if let Some(nt) = notes {
            r["notes"] = nt;
        }
    });
    Ok(report)
}

fn route(b: &Brain, c: &Call, sample: bool) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let empty = json!({});
    let x = match form_of(&bd, "build", "items", &empty) {
        Ok(w) => w.clone(),
        Err(e) => return Reply::err(400, &e),
    };
    reply(start_build(b, &x, get(&bd, "unload") == Some(&json!(true)), sample))
}

/// POST /api/lab/build.
pub fn build_route(b: &Brain, c: &Call) -> Reply {
    route(b, c, false)
}

/// POST /api/lab/build/sample.
pub fn sample_route(b: &Brain, c: &Call) -> Reply {
    route(b, c, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idea(kind: &'static str, n: usize) -> Idea {
        Idea { key: format!("{kind}:{n}"), kind, skill: "s".into(), name: "f".into(), at: n, text: String::new(), user: String::new(), assistant: String::new(), up: false }
    }

    #[test]
    fn the_sample_takes_turns_over_the_kinds() {
        let ideas = vec![idea("material", 1), idea("material", 2), idea("chats", 3), idea("material", 4), idea("voice", 5)];
        let got: Vec<String> = pick_sample(&ideas, 4).into_iter().map(|i| i.key).collect();
        assert_eq!(got, ["material:1", "chats:3", "voice:5", "material:2"]);
        assert_eq!(pick_sample(&ideas, 12).len(), 5);
    }
}
