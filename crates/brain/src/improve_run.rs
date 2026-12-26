// The self-improvement run (improve.rs): bob-core --improve <home> <config.json>, started by the desktop's job queue at
// the time the person picked, and killed by it the moment the PC is used, a game opens or the hours are over. So every
// finished answer is written at once, and a run carries on from what is there. It works down the stack: do skills help,
// then every skill, several at a time over one loaded model. It writes only to record.json, run.json and work/ in
// <home>/improve; what wins waits there for the person's yes.
//
// Work is kept by what was asked, not by night: work/<arm>.jsonl holds each answer of one arm (the model, this build, the
// skill files) with the question's fingerprint, so the present version's answers are never worked out twice.
// A hidden question's row says right or wrong and nothing else, and no hidden question or answer reaches the rewriting.

use crate::agent::request::{self, Think};
use crate::agent::stream::{self, Wait};
use crate::improve::{self, compare, key, sentence, skill_file, skill_key, wins, Sets, TRIES};
use crate::trial::{run as ask_one, Case, Door, How};
use crate::{js, skills, Brain, Home};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Questions answered at once, and the context each has. choices.json `slots` changes the first.
const SLOTS: usize = 4;
const SLOT_CTX: u64 = 16384;
/// The longest one question may take.
const MINUTES: u64 = 10;
/// Wrong answers shown for a rewrite, and the longest guide it may write.
const SHOWN: usize = 8;
const LONGEST: usize = 2400;

type Res<T> = Result<T, String>;

/// Everything one run shares between its threads.
pub struct Run<'a> {
    pub home: &'a Home,
    pub cfg: Value,
    pub sets: Sets,
    pub ctx: u64,
    /// This build: another one asks everything again, since the app's own prompt may have changed.
    pub build: String,
    free: Mutex<Vec<Door>>,
    freed: Condvar,
    slots: usize,
    record: Mutex<Value>,
    arms: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    asked: AtomicU64,
    began: Instant,
}

#[derive(Clone)]
struct Arm {
    skills: Option<Vec<String>>,
    id: String,
}

#[derive(Clone)]
struct Row {
    right: bool,
    tokens: u64,
    answer: String,
}

impl<'a> Run<'a> {
    pub fn new(home: &'a Home, cfg: Value, sets: Sets, doors: Vec<Door>, ctx: u64, build: String) -> Self {
        Run { home, cfg, sets, ctx, build, slots: doors.len(), free: Mutex::new(doors), freed: Condvar::new(), record: Mutex::new(improve::read(home, "record.json")), arms: Default::default(), asked: AtomicU64::new(0), began: Instant::now() }
    }
    fn model(&self) -> String {
        improve::model(&self.cfg)
    }
    fn change(&self, f: impl FnOnce(&mut Value)) -> Res<()> {
        let mut r = self.record.lock().unwrap();
        f(&mut r);
        improve::write(self.home, "record.json", &r)
    }
    fn say(&self, state: &str, says: &str) {
        let n = self.asked.load(Ordering::SeqCst);
        let min = self.began.elapsed().as_secs_f64() / 60.0;
        let v = json!({ "state": state, "says": says, "asked": n, "perHour": if min > 1.0 { (n as f64 * 60.0 / min).round() } else { 0.0 }, "at": js::now_ms() as i64 });
        let _ = improve::write(self.home, "run.json", &v);
        // The queue's runner stops a job that goes quiet.
        if let Ok(beat) = std::env::var("NPC_QUEUE_HEARTBEAT") {
            let _ = std::fs::write(beat, says);
        }
    }
    /// Does `f` with one of the server's slots, once one is free.
    fn slot<T>(&self, f: impl FnOnce(&Door) -> T) -> T {
        let mut free = self.free.lock().unwrap();
        let door = loop {
            match free.pop() {
                Some(d) => break d,
                None => free = self.freed.wait(free).unwrap(),
            }
        };
        drop(free);
        let r = f(&door);
        self.free.lock().unwrap().push(door);
        self.freed.notify_one();
        r
    }
    fn arm(&self, skills: Option<Vec<String>>) -> Arm {
        let all = skills.as_ref().map_or("off".into(), |s| format!("on\u{1f}{}", s.join("\u{1f}")));
        Arm { id: key(&[&self.model(), &self.build, &all]), skills }
    }
    /// The person's skills, with `file` in the place of `name`'s own.
    fn with(&self, name: &str, file: &str) -> Vec<String> {
        let mut all = improve::own_skills(self.home);
        all.retain(|t| skills::parse(t).is_some_and(|s| s.name != name));
        all.push(file.to_string());
        all
    }

    /// Every case's answer by this arm, by the case's id: those already worked out from its file, the rest asked now.
    fn answers(&self, arm: &Arm, list: &[&Case], hidden: bool) -> Res<HashMap<String, Row>> {
        // Two skills share the present version's answers: whoever comes second waits, then reads them.
        let turn = self.arms.lock().unwrap().entry(arm.id.clone()).or_default().clone();
        let _turn = turn.lock().unwrap_or_else(|e| e.into_inner());
        let file = improve::dir(self.home).join("work").join(format!("{}.jsonl", arm.id));
        std::fs::create_dir_all(file.parent().expect("has a folder")).map_err(|e| e.to_string())?;
        let old = std::fs::read_to_string(&file).unwrap_or_default();
        let mut known: HashMap<String, Row> = old.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).map(|r| (r["q"].as_str().unwrap_or("").to_string(), Row { right: r["right"] == true, tokens: r["tokens"].as_u64().unwrap_or(0), answer: r["answer"].as_str().unwrap_or("").into() })).collect();
        let mark = |c: &Case| key(&[&c.line]);
        let todo: Vec<&&Case> = list.iter().filter(|c| !known.contains_key(&mark(c))).collect();
        if !todo.is_empty() {
            let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&file).map_err(|e| e.to_string())?;
            if !old.is_empty() && !old.ends_with('\n') {
                writeln!(out).map_err(|e| e.to_string())?; // a line cut short by the last stop
            }
            let how = How { settings: json!({ "llamacpp": { "ctx": self.ctx, "testSeed": 7 } }), model: self.model(), effort: "low".into(), ctx: self.ctx, most: Duration::from_secs(MINUTES * 60), skills: arm.skills.clone() };
            let (next, failed, out, fresh) = (AtomicUsize::new(0), Mutex::new(Vec::<String>::new()), Mutex::new(out), Mutex::new(Vec::new()));
            let one = || {
                while let Some(c) = todo.get(next.fetch_add(1, Ordering::SeqCst)).filter(|_| failed.lock().unwrap().len() < 3) {
                    let row = self.slot(|door| ask_one(c, false, &how, door).and_then(|r| {
                        let e = &r["turns"][0]["error"];
                        // Too long counts as wrong; anything else is the engine's trouble, not the answer's.
                        if e.is_null() || e.as_str().is_some_and(|e| e.starts_with("stopped: over the time limit")) { Ok(r) } else { Err(e.as_str().map_or_else(|| e.to_string(), str::to_string)) }
                    }));
                    match row {
                        Ok(r) => {
                            let answer = if hidden { String::new() } else { r["turns"][0]["answer"].as_str().unwrap_or("").to_string() };
                            let row = Row { right: r["right"] == true, tokens: r["tokens"].as_u64().unwrap_or(0), answer };
                            let mut line = json!({ "q": mark(c), "right": row.right, "tokens": row.tokens });
                            if !hidden {
                                line["id"] = json!(c.id);
                                line["answer"] = json!(row.answer);
                            }
                            let mut f = out.lock().unwrap();
                            if let Err(e) = writeln!(f, "{line}").and_then(|_| f.flush()) {
                                failed.lock().unwrap().extend(vec![e.to_string(); 3]);
                            }
                            drop(f);
                            fresh.lock().unwrap().push((mark(c), row));
                            let n = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
                            self.say("running", &format!("{n} questions answered in this run."));
                        }
                        Err(e) => failed.lock().unwrap().push(e),
                    }
                }
            };
            std::thread::scope(|s| (0..self.slots).for_each(|_| { s.spawn(one); }));
            known.extend(fresh.into_inner().unwrap());
            if let Some(e) = failed.into_inner().unwrap().first() {
                return Err(format!("A question couldn't be asked: {e}"));
            }
        }
        list.iter().map(|c| known.get(&mark(c)).cloned().map(|r| (c.id.clone(), r)).ok_or_else(|| "a question has no answer".to_string())).collect()
    }

    fn versus(&self, old: &Arm, new: &Arm, list: &[&Case], hidden: bool) -> Res<Value> {
        let (a, b) = (self.answers(old, list, hidden)?, self.answers(new, list, hidden)?);
        Ok(compare(&list.iter().map(|c| ((a[&c.id].right, a[&c.id].tokens), (b[&c.id].right, b[&c.id].tokens))).collect::<Vec<_>>()))
    }

    /// Do skills help: every practice question with skills off, then on.
    fn check(&self) -> Res<()> {
        let all: Vec<&Case> = self.sets.practice.iter().collect();
        let k = improve::check_key(self.home, &self.model(), &self.sets);
        let c = self.versus(&self.arm(None), &self.arm(Some(improve::own_skills(self.home))), &all, false)?;
        eprintln!("skills off against on: {}", sentence(&c));
        self.change(|r| r["check"] = json!({ "key": k, "result": c, "at": js::now_ms() as i64 }))
    }

    /// One skill: rewritten from its wrong answers, tried, and proposed when it wins both tests.
    fn skill(&self, name: &str) -> Res<()> {
        let Some(rules) = &self.sets.rules else { return Ok(()) };
        let was = skill_file(self.home, name).ok_or(format!("no skill named {name}"))?;
        let k = skill_key(&self.model(), &self.sets, &was);
        let (practice, hidden): (Vec<&Case>, Vec<&Case>) = (self.sets.practice.iter().filter(|c| c.skill == name).collect(), self.sets.hidden.iter().filter(|c| c.skill == name).collect());
        let old = self.arm(Some(improve::own_skills(self.home)));
        let mine = |r: &Value| r["skills"][&k].clone();
        let end = |words: &str| {
            eprintln!("{name}: {words}");
            self.change(|r| {
                r["skills"][&k]["done"] = json!(words);
                r["skills"][&k]["trying"] = Value::Null;
            })
        };
        self.change(|r| {
            if !r["skills"].is_object() {
                r["skills"] = json!({});
            }
            if !r["skills"][&k].is_object() {
                r["skills"][&k] = json!({ "skill": name, "tries": [] });
            }
        })?;
        loop {
            let me = mine(&self.record.lock().unwrap());
            let tries = me["tries"].as_array().cloned().unwrap_or_default();
            if tries.len() >= TRIES {
                return end(&format!("No better version in {TRIES} tries."));
            }
            let answers = self.answers(&old, &practice, false)?;
            let wrong: Vec<(&Case, &str)> = practice.iter().filter(|c| !answers[&c.id].right).map(|c| (*c, answers[&c.id].answer.as_str())).collect();
            if wrong.is_empty() {
                return end("Every practice question was already right.");
            }
            let failed_try = |text: &str, why: String| {
                eprintln!("{name}, try {}: {why}", tries.len() + 1);
                self.change(|r| {
                    if let Some(l) = r["skills"][&k]["tries"].as_array_mut() {
                        l.push(json!({ "text": text, "why": why, "at": js::now_ms() as i64 }));
                    }
                    r["skills"][&k]["trying"] = Value::Null;
                })
            };
            // A rewrite a stopped run was still trying is carried on with, not written again.
            let text = match me["trying"]["text"].as_str() {
                Some(t) => t.to_string(),
                None => {
                    let said = self.slot(|door| self.rewrite(door, &was, &wrong, &tries))?;
                    match new_file(&was, &said, &practice) {
                        Ok(t) => t,
                        Err(why) => {
                            failed_try(&said, format!("The rewrite couldn't be used: {why}"))?;
                            continue;
                        }
                    }
                }
            };
            self.change(|r| r["skills"][&k]["trying"]["text"] = json!(text))?;
            let new = self.arm(Some(self.with(name, &text)));
            let p = self.versus(&old, &new, &practice, false)?;
            if !wins(&p, &rules.practice, rules.max_slower) {
                failed_try(&text, format!("Practice: {}", sentence(&p)))?;
                continue;
            }
            // The hidden test, for clear winners only. Each look is counted before it is taken.
            let look = improve::look_key(&self.sets, name);
            if me["trying"]["looked"] != true {
                if self.record.lock().unwrap()["hiddenUses"][&look].as_u64().unwrap_or(0) >= rules.hidden_uses {
                    return Ok(());
                }
                self.change(|r| {
                    r["hiddenUses"][&look] = json!(r["hiddenUses"][&look].as_u64().unwrap_or(0) + 1);
                    r["skills"][&k]["trying"]["looked"] = json!(true);
                })?;
            }
            let h = self.versus(&old, &new, &hidden, true)?;
            if !wins(&h, &rules.hidden, rules.max_slower) {
                failed_try(&text, "It won the practice test and not the hidden one.".into())?;
                continue;
            }
            let title = skills::parse(&was).map_or(name.to_string(), |s| s.title);
            let new_k = skill_key(&self.model(), &self.sets, &text);
            self.change(|r| {
                if !r["proposals"].is_array() {
                    r["proposals"] = json!([]);
                }
                if let Some(l) = r["proposals"].as_array_mut() {
                    l.push(json!({ "id": key(&[&k, &text]), "skill": name, "title": title, "was": was, "text": text, "practice": p, "hidden": h, "at": js::now_ms() as i64 }));
                }
                // The new version, once in use, has been gone through too.
                r["skills"][&new_k] = json!({ "skill": name, "tries": [], "done": "This version came from self-improvement." });
            })?;
            return end(&format!("A better version was found. Hidden test: {}", sentence(&h)));
        }
    }

    /// The model reads its wrong practice answers and writes the guide again.
    fn rewrite(&self, door: &Door, was: &str, wrong: &[(&Case, &str)], tries: &[Value]) -> Res<String> {
        let old = skills::parse(was).ok_or("the skill can't be read")?;
        let cut = |s: &str, n: usize| -> String { let c: Vec<char> = s.trim().chars().collect(); if c.len() <= n { c.iter().collect() } else { format!("{} [...] {}", c[..n / 2].iter().collect::<String>(), c[c.len() - n / 2..].iter().collect::<String>()) } };
        // Each try sees other wrong answers first.
        let from = tries.len() * SHOWN % wrong.len();
        let shown: Vec<String> = wrong.iter().cycle().skip(from).take(SHOWN.min(wrong.len())).map(|(c, a)| {
            let check = c.check.as_ref().unwrap_or(&Value::Null);
            format!("Question:\n{}\n\nThe answer given (wrong):\n{}\n\nHow it is marked:\n{check}", cut(c.question(), 1200), cut(a, 1200))
        }).collect();
        let before: Vec<String> = tries.iter().rev().take(2).map(|t| format!("{}\nResult: {}", cut(t["text"].as_str().unwrap_or(""), LONGEST), t["why"].as_str().unwrap_or(""))).collect();
        let before = if before.is_empty() { String::new() } else { format!("\n\nEarlier rewrites that did not help. Try something different:\n\n{}", before.join("\n\n")) };
        let ask = format!(
            "You are improving a short guide that an assistant reads before each job. The guide's subject: {} ({}).\n\nThe guide now:\n{}\n\nQuestions the assistant got wrong with it ({} in all, some shown):\n\n{}{before}\n\nWork out what goes wrong in general, then write the guide again so that it prevents those mistakes. Keep what works. Say how to work; put in no facts, no answers and nothing about these particular questions, since it is tested on others too. Short bullet points in plain words, at most {LONGEST} characters in all.\n\nReply with the new guide only.",
            old.title, old.description, old.body, wrong.len(), shown.join("\n\n---\n\n")
        );
        let model = self.model();
        let mut body = request::body(&request::Ask { model: &model, messages: &[json!({ "role": "user", "content": ask })], tools: &[], loaded_ctx: Some(self.ctx / 2), think: Think::Low, coding: false, one_slot: true, lc: None, presets: None }).map_err(|e| format!("{e:?}"))?;
        body["seed"] = json!(tries.len() + 1);
        stream::chat(door.port, &body.to_string(), &Wait::default(), &AtomicBool::new(false), &mut |_| {}).map(|o| o.content).map_err(|e| format!("The guide couldn't be rewritten: {e:?}"))
    }

    /// The whole run: the check and every skill that is next, side by side.
    pub fn go(&self) -> Res<()> {
        let next: Vec<Value> = improve::stack(&self.cfg, self.home, &self.sets).into_iter().filter(|i| i["state"] == "next").collect();
        if next.is_empty() {
            self.say("done", "Nothing in the stack could be worked on.");
            return Ok(());
        }
        self.say("running", "The model is loaded.");
        let all: Vec<Res<()>> = std::thread::scope(|s| {
            let hands: Vec<_> = next.iter().map(|i| s.spawn(move || match i["kind"].as_str() {
                Some("check") => self.check(),
                Some("skill") => self.skill(i["skill"].as_str().unwrap_or("")),
                _ => Ok(()),
            })).collect();
            hands.into_iter().map(|h| h.join().unwrap_or(Err("a part of the run crashed".into()))).collect()
        });
        if let Some(e) = all.into_iter().find_map(Result::err) {
            self.say("failed", &e);
            return Err(e);
        }
        self.say("done", &format!("Everything a run could do is done. {} questions answered.", self.asked.load(Ordering::SeqCst)));
        Ok(())
    }
}

/// The rewritten guide as a whole skill file: the old front matter, the new text. Err: why it can't be used.
fn new_file(was: &str, said: &str, questions: &[&Case]) -> Res<String> {
    let was = was.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let old = skills::parse(&was).ok_or("the old one can't be read")?;
    let mut t = said.trim().to_string();
    for (a, b) in [("\u{2018}", "'"), ("\u{2019}", "'"), ("\u{201c}", "\""), ("\u{201d}", "\""), ("\u{2013}", "-"), ("\u{2014}", "-"), ("\u{2022}", "-"), ("\u{2026}", "...")] {
        t = t.replace(a, b);
    }
    // Models like to fence what they were asked to write, or to copy the front matter.
    if t.starts_with("```") {
        t = t.split_once('\n').map_or("", |x| x.1).trim_end().trim_end_matches("```").trim().to_string();
    }
    if let Some(s) = skills::parse(&t) {
        t = s.body;
    }
    let long = t.chars().count();
    if !(80..=LONGEST).contains(&long) {
        return Err(format!("it is {long} characters long"));
    }
    if t.chars().any(|c| c as u32 >= 0x2000) {
        return Err("it has symbols a guide doesn't use".into());
    }
    if t == old.body {
        return Err("it is the same as before".into());
    }
    let flat = |s: &str| s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let guide = flat(&t);
    for q in questions {
        let q: Vec<char> = flat(q.question()).chars().collect();
        if q.windows(50).step_by(10).filter(|w| guide.contains(&w.iter().collect::<String>())).count() > 1 {
            return Err("it copies a practice question".into());
        }
    }
    let end = was[4..].find("\n---").ok_or("the old one can't be read")? + 4;
    Ok(format!("{}\n---\n{t}\n", &was[..end]))
}

/// bob-core --improve <home> <config.json>. The exit code: 0 when it ran to the end.
pub fn main(args: &[String]) -> i32 {
    let [agent, config] = args else {
        eprintln!("use: --improve <home folder> <config.json>");
        return 2;
    };
    let config = PathBuf::from(config);
    let home = Home::new(config.clone(), Some(PathBuf::from(agent)), &js::read_json(&config).unwrap_or(Value::Null));
    let b = Brain::new(home);
    match whole(&b) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            let _ = improve::write(&b.home, "run.json", &json!({ "state": "failed", "says": e, "at": js::now_ms() as i64 }));
            1
        }
    }
}

fn whole(b: &Brain) -> Res<()> {
    let cfg = b.cfg();
    let sets = improve::sets(&b.home)?;
    let nothing = !improve::stack(&cfg, &b.home, &sets).iter().any(|i| i["state"] == "next");
    let slots = improve::read(&b.home, "choices.json")["slots"].as_u64().unwrap_or(SLOTS as u64).clamp(1, 16) as usize;
    if nothing {
        return Run::new(&b.home, cfg, sets, vec![], SLOT_CTX, String::new()).go();
    }
    improve::write(&b.home, "run.json", &json!({ "state": "running", "says": "Loading the model.", "at": js::now_ms() as i64 }))?;
    let h = crate::library_facts::here_of(b, None)?;
    let log = |t: &str| eprintln!("{t}");
    let began = Instant::now();
    let serve = crate::lab_run::Serve { ctx: Some(SLOT_CTX * slots as u64), args: vec!["-np".into(), slots.to_string()], card_only: true, ..Default::default() };
    let mut srv = crate::lab_run::start_server(&h.exe, &h.gguf, serve, &h.env, &Default::default(), &log).map_err(|e| format!("The model didn't load: {e}"))?;
    eprintln!("the model loaded in {:.0} s", began.elapsed().as_secs_f32());
    let r = doors(&srv.url(), slots).and_then(|d| Run::new(&b.home, cfg, sets, d, SLOT_CTX, build()).go());
    srv.stop();
    r
}

pub fn doors(url: &str, slots: usize) -> Res<Vec<Door>> {
    (0..slots).map(|i| Door::open(url, i)).collect()
}

/// This program's own fingerprint.
fn build() -> String {
    std::env::current_exe().ok().and_then(|p: PathBuf| crate::hash::sha256_file(Path::new(&p)).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rewrite_keeps_the_front_matter_and_is_refused_when_it_copies_or_runs_long() {
        let was = "---\nname: chat\ntitle: Chat\njob: bob\n---\n- Old.\n";
        let good = "- Work it out step by step, then check the result against the question before you answer.";
        let q = crate::trial::cases(&json!({ "id": "a", "date": "2026-12-26", "question": "A train leaves the town of Osk at 14:35 and needs ninety-five minutes to get to Varn by the sea. When is it there?" }).to_string(), "q").unwrap();
        let f = new_file(was, &format!("```markdown\n{good}\n```"), &[&q[0]]).unwrap();
        assert_eq!(f, format!("---\nname: chat\ntitle: Chat\njob: bob\n---\n{good}\n"));
        assert_eq!(new_file(was, &format!("---\nname: other\n---\n{good}"), &[]).unwrap(), f, "its own name and job can't be changed");
        assert!(new_file(was, &"x".repeat(LONGEST + 1), &[]).is_err());
        assert!(new_file(was, "- Old.", &[]).is_err());
        assert!(new_file(was, &format!("{good} A train leaves the town of Osk at 14:35 and needs ninety-five minutes to get to Varn by the sea."), &[&q[0]]).is_err());
    }
}
