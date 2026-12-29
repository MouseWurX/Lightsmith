// The self-improvement run (improve.rs): bob-core --improve <home> <config.json>, started by the desktop's job queue at
// the time the person picked, and killed by it the moment the PC is used, a game opens or the hours are over. So every
// finished answer is written at once, and a run carries on from what is there. First it checks the test itself, then it
// takes the weak points one after another, the worst first. The questions of each go to one loaded model several at a
// time, which keeps every slot busy, so two weak points side by side would finish no sooner; and each edit builds on
// the last win. Weak points no edit fixed get lessons (improve_lessons.rs). What is kept is decided in
// improve_rules.rs. It writes only in <home>/improve (record.json, run.json, speed.json, hidden-results.json, the
// lesson files, work/ and engine/); what wins waits there for a yes.
//
// Work is kept by what was asked, not by night: work/<arm>.jsonl holds each answer of one arm (the model, this build,
// the skill files) with the fingerprint of the question and seed, so the present version is never worked out twice. A
// hidden question's row says right or wrong and which skills were read, nothing else, and stays, so that a kept version
// is not asked again when the next edit is tested against it. Of a hidden test only how it came out, and for a change
// that won but did harm the kinds it hurt, reaches the record, the log or the model that writes the edits; its numbers
// go in hidden-results.json, for the person.

use crate::agent::request::{self, Think};
use crate::agent::stream::{self, Wait};
use crate::engine::server::{Engine, Opts};
use crate::improve::{self, key, skill_file, Sets, TRIES};
use crate::improve_needs::{predict, Seen};
use crate::improve_rules::{self, ahead, behind, check_json, compare, sentence, summary, Judged, Mark, Rules, Tier};
use crate::trial::{run as ask_one, Case, Door, How};
use crate::{improve_lessons as lessons, js, skills, Brain, Home};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Questions answered at once, and the context each has. choices.json `slots` changes the first.
const SLOTS: usize = 4;
const SLOT_CTX: u64 = 16384;
/// The longest one question may take.
const MINUTES: u64 = 10;
/// Answers an edit must gain in the quick try, and so the least that must be wrong for a gain to show; and how many fewer
/// a finished weak point must get right to open again. Models' numbers, starting guesses.
const WORTH: f64 = 2.0;
const FELL: f64 = 3.0;
/// The most lines one edit may add, remove or replace.
const CHANGES: usize = 3;
/// Wrong answers shown for an edit, and the longest guide.
const SHOWN: usize = 8;
const LONGEST: usize = 2400;
/// Once a guide is this many times its first length, an edit may only take lines out.
const GROWN: f64 = 1.5;
/// The fix this run can make by itself, by its name in fixes.json.
const SKILL_EDIT: &str = "skill edit";

type Res<T> = Result<T, String>;

/// Everything one run shares between its threads.
pub struct Run<'a> {
    pub home: &'a Home,
    pub cfg: Value,
    pub sets: Sets,
    pub ctx: u64,
    free: Mutex<Vec<Door>>,
    freed: Condvar,
    slots: usize,
    record: Mutex<Value>,
    /// What the run is at, for the page.
    doing: Mutex<String>,
    asked: AtomicU64,
    began: Instant,
    /// Answers and the seconds they took, over every run with this model and as many at once.
    speed: Mutex<(u64, f64)>,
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
    /// What is wrong with a wrong answer (trial.rs `signs`), and the skills that were read for it.
    signs: Vec<String>,
    skills: Vec<String>,
}

/// Every question's rows, one for each seed.
type Rows = HashMap<String, Vec<Row>>;

impl<'a> Run<'a> {
    pub fn new(home: &'a Home, cfg: Value, sets: Sets, doors: Vec<Door>, ctx: u64) -> Self {
        let (old, me) = (improve::read(home, "speed.json"), improve::model_id(&cfg));
        let speed = if old["model"] == json!(me) && old["atOnce"] == json!(doors.len()) { (old["answers"].as_u64().unwrap_or(0), old["secs"].as_f64().unwrap_or(0.0)) } else { (0, 0.0) };
        Run { speed: Mutex::new(speed), home, cfg, sets, ctx, slots: doors.len(), free: Mutex::new(doors), freed: Condvar::new(), record: Mutex::new(improve::read(home, "record.json")), doing: Mutex::default(), asked: AtomicU64::new(0), began: Instant::now() }
    }
    fn model(&self) -> String {
        improve::model(&self.cfg)
    }
    /// The model as the record's keys name it.
    fn id(&self) -> String {
        improve::model_id(&self.cfg)
    }
    fn change(&self, f: impl FnOnce(&mut Value)) -> Res<()> {
        let mut r = self.record.lock().unwrap();
        for k in ["points", "check", "hiddenUses", "lessons", "line", "kept", "front", "looks"] {
            if !r[k].is_object() {
                r[k] = json!({});
            }
        }
        if !r["proposals"].is_array() {
            r["proposals"] = json!([]);
        }
        f(&mut r);
        improve::write(self.home, "record.json", &r)
    }
    fn at(&self, pointer: &str) -> Value {
        self.record.lock().unwrap().pointer(pointer).cloned().unwrap_or(Value::Null)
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
    fn now(&self, doing: &str) {
        eprintln!("{doing}");
        *self.doing.lock().unwrap() = doing.to_string();
        self.say("running", doing);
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
        let all = skills.clone().map_or("off".into(), |mut s| {
            s.sort();
            format!("on\u{1f}{}", s.join("\u{1f}"))
        });
        // Another build asks everything again, since the app's own prompt may have changed.
        Arm { id: key(&[&self.id(), improve::build(), &all]), skills }
    }
    /// The person's skills, with `file` in the place of `name`'s own.
    fn with(&self, name: &str, file: &str) -> Arm {
        let mut all = improve::own_skills(self.home);
        all.retain(|t| skills::parse(t).is_some_and(|s| s.name != name));
        // A built-in text is there without a file of its own, so it makes no other arm.
        if skills::built_in_file(name).is_none_or(|b| b.trim() != file.trim()) {
            all.push(file.to_string());
        }
        self.arm(Some(all))
    }
    fn work(&self, arm: &Arm, hidden: bool) -> PathBuf {
        improve::dir(self.home).join("work").join(format!("{}{}.jsonl", if hidden { "hidden-" } else { "" }, arm.id))
    }

    /// Every case's answers by this arm, one for each seed: those already worked out from its file, the rest asked now.
    fn answers(&self, arm: &Arm, list: &[&Case], hidden: bool, seeds: &[u64]) -> Res<Rows> {
        let file = self.work(arm, hidden);
        std::fs::create_dir_all(file.parent().expect("has a folder")).map_err(|e| e.to_string())?;
        let old = std::fs::read_to_string(&file).unwrap_or_default();
        let mut known = rows_of(&old);
        let todo: Vec<(&Case, u64)> = seeds.iter().flat_map(|s| list.iter().map(move |c| (*c, *s))).filter(|(c, s)| !known.contains_key(&mark(c, *s))).collect();
        if !todo.is_empty() {
            let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&file).map_err(|e| e.to_string())?;
            if !old.is_empty() && !old.ends_with('\n') {
                writeln!(out).map_err(|e| e.to_string())?; // a line cut short by the last stop
            }
            let how = How { settings: json!({ "llamacpp": { "ctx": self.ctx } }), model: self.model(), effort: "low".into(), ctx: self.ctx, most: Duration::from_secs(MINUTES * 60), skills: arm.skills.clone(), seed: None, whole: false, web: None };
            let doing = self.doing.lock().unwrap().clone();
            let (before, start) = (*self.speed.lock().unwrap(), Instant::now());
            let (next, failed, out, fresh) = (AtomicUsize::new(0), Mutex::new(Vec::<String>::new()), Mutex::new(out), Mutex::new(Vec::new()));
            let one = || {
                while let Some((c, seed)) = todo.get(next.fetch_add(1, Ordering::SeqCst)).filter(|_| failed.lock().unwrap().len() < 3) {
                    let how = How { seed: Some(*seed), ..how.clone() };
                    let row = self.slot(|door| ask_one(c, false, &how, door).and_then(|r| {
                        let e = &r["turns"][0]["error"];
                        // Too long counts as wrong; anything else is the engine's trouble, not the answer's.
                        if e.is_null() || e.as_str().is_some_and(|e| e.starts_with("stopped: over the time limit")) { Ok(r) } else { Err(e.as_str().map_or_else(|| e.to_string(), str::to_string)) }
                    }));
                    match row {
                        Ok(r) => {
                            let answer = if hidden { String::new() } else { r["turns"][0]["answer"].as_str().unwrap_or("").to_string() };
                            let row = Row { right: r["right"] == true, tokens: r["tokens"].as_u64().unwrap_or(0), answer, signs: if hidden { vec![] } else { strings(&r["turns"][0]["signs"]) }, skills: strings(&r["skills"]) };
                            let mut line = json!({ "q": mark(c, *seed), "right": row.right, "tokens": row.tokens, "skills": row.skills });
                            if !hidden {
                                line["id"] = json!(c.id);
                                line["seed"] = json!(seed);
                                line["answer"] = json!(row.answer);
                                line["signs"] = json!(row.signs);
                            }
                            let mut f = out.lock().unwrap();
                            if let Err(e) = writeln!(f, "{line}").and_then(|_| f.flush()) {
                                failed.lock().unwrap().extend(vec![e.to_string(); 3]);
                            }
                            drop(f);
                            let n = {
                                let mut l = fresh.lock().unwrap();
                                l.push((mark(c, *seed), row));
                                l.len()
                            };
                            self.asked.fetch_add(1, Ordering::SeqCst);
                            {
                                let mut speed = self.speed.lock().unwrap();
                                *speed = (before.0 + n as u64, before.1 + start.elapsed().as_secs_f64());
                                let _ = improve::write(self.home, "speed.json", &json!({ "model": self.id(), "atOnce": self.slots, "answers": speed.0, "secs": speed.1 }));
                            }
                            self.say("running", &format!("{doing} {n} of {}.", todo.len()));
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
        list.iter().map(|c| Ok((c.id.clone(), seeds.iter().map(|s| known.get(&mark(c, *s)).cloned().ok_or_else(|| "a question has no answer".to_string())).collect::<Res<Vec<Row>>>()?))).collect()
    }

    /// The seeds of a round trip over the practice set; `turn` 0 is the one every version is compared on.
    fn seeds(&self, turn: u64) -> Vec<u64> {
        (1..=self.sets.rules.as_ref().map_or(1, |r| r.practice_rounds)).map(|s| s + turn * 100).collect()
    }

    fn marks(list: &[&Case], a: &Rows, b: &Rows) -> Vec<Mark> {
        let of = |r: &Rows, c: &Case| { let l = &r[&c.id]; [l.iter().filter(|x| x.right).count() as u64, l.len() as u64, l.iter().map(|x| x.tokens).sum()] };
        list.iter().map(|c| Mark { q: key(&[&c.line]), kind: improve::kind(c).into(), group: c.group.clone(), old: of(a, c), new: of(b, c) }).collect()
    }
    /// Both versions' answers to the same questions with the same seeds. What was asked before is not asked again.
    fn versus(&self, old: &Arm, new: &Arm, list: &[&Case], hidden: bool, seeds: &[u64]) -> Res<Vec<Mark>> {
        Ok(Self::marks(list, &self.answers(old, list, hidden, seeds)?, &self.answers(new, list, hidden, seeds)?))
    }

    fn hidden(&self, skill: &str) -> Vec<&Case> {
        self.sets.hidden.iter().filter(|c| c.skill == skill).collect()
    }
    /// Notes one more change tested on the hidden set. False: the set is worn out, or there is none. `place`: where in the
    /// record this test is noted, so a stopped one isn't counted twice.
    fn look(&self, rules: &Rules, old: &Arm, new: &Arm, skill: &str, place: &str) -> Res<bool> {
        let look = improve::look_key(&self.sets, skill);
        let mark = format!("{}/{}/{}", self.sets.hidden_id, old.id, new.id);
        if self.hidden(skill).is_empty() {
            return Ok(false);
        }
        if self.at(&format!("{place}/looked")) != json!(mark) {
            let n = self.at("/hiddenUses")[&look].as_u64().unwrap_or(0);
            if n >= rules.hidden_uses {
                return Ok(false);
            }
            self.change(|r| {
                r["hiddenUses"][&look] = json!(n + 1);
                if let Some(p) = r.pointer_mut(place) {
                    p["looked"] = json!(mark);
                }
            })?;
        }
        Ok(true)
    }
    /// A hidden test's numbers, for the person's eyes only.
    fn told(&self, id: &str, title: &str, point: Option<&str>, j: &Judged) -> Res<()> {
        let mut all = improve::read(self.home, "hidden-results.json");
        let checks: Vec<Value> = j.checks.iter().map(|(k, c)| json!({ "name": k, "is": check_json(c) })).collect();
        all[id] = json!({ "title": title, "point": point, "tier": j.tier.name(), "hurt": j.hurt, "checks": checks, "marks": j.marks.iter().map(Mark::json).collect::<Vec<_>>(), "at": js::now_ms() as i64 });
        improve::write(self.home, "hidden-results.json", &all)
    }

    /// The skill's text as it was when it entered the loop, kept with the model that read it. It never moves; another model
    /// starts the line of kept versions afresh.
    fn first(&self, skill: &str) -> Res<String> {
        let v = self.at("/kept")[skill][0].clone();
        if let Some(t) = v["text"].as_str().filter(|_| v["model"] == json!(self.id())) {
            return Ok(t.to_string());
        }
        let t = skill_file(self.home, skill).ok_or(format!("no skill named {skill}"))?;
        self.change(|r| {
            r["kept"][skill] = json!([{ "text": t, "model": self.id() }]);
            for k in ["front", "line"] {
                if let Some(o) = r[k].as_object_mut().filter(|_| !v.is_null()) {
                    o.remove(skill);
                }
            }
        })?;
        Ok(t)
    }

    /// The hidden test of an edit made for weak point `k`, in small steps. None: the set is worn out, or there is none.
    fn secret(&self, rules: &Rules, old: &Arm, new: &Arm, skill: &str, k: &str, id: &str, place: &str) -> Res<Option<Judged>> {
        let first = self.with(skill, &self.first(skill)?);
        if !self.look(rules, old, new, skill, place)? {
            return Ok(None);
        }
        // A promising edit's earlier answers count too.
        let mut before: Vec<Mark> = improve::read(self.home, "hidden-results.json")[id]["marks"].as_array().into_iter().flatten().map(Mark::from).collect();
        before.retain(|m| !self.sets.hidden.iter().any(|c| key(&[&c.line]) == m.q));
        let mut used = false;
        let mut j = improve_rules::steps(rules, k, before, &mut |a| {
            let list: Vec<&Case> = self.hidden(skill).into_iter().filter(|c| (a.kinds)(improve::kind(c))).collect();
            let seeds: Vec<u64> = (a.from + 1..=a.from + a.rounds).collect();
            let is = self.answers(new, &list, true, &seeds)?;
            used |= is.values().flatten().any(|r| r.skills.iter().any(|s| s == skill));
            Ok(Self::marks(&list, &self.answers(if a.first { &first } else { old }, &list, true, &seeds)?, &is))
        })?;
        // A text that never came into play can't be what made it better.
        if !used && [Tier::Active, Tier::Held].contains(&j.tier) {
            (j.tier, j.hurt) = (Tier::Promising, vec![]);
        }
        self.told(id, &improve::title(k), Some(k), &j)?;
        Ok(Some(j))
    }

    /// The fix most likely to help a change that won but hurt other kinds. It is worked out on practice questions of those
    /// kinds that the older version got right and the held one gets wrong: which come back with the older text or none,
    /// against only asking again. The other trials (a fact, the engine's settings, the weights) can't be made here.
    fn needs(&self, rules: &Rules, skill: &str, k: &str, was: &str, text: &str, j: &Judged) -> Res<Value> {
        let Some(table) = &self.sets.fixes else { return Ok(json!({ "hurt": j.hurt, "why": "there is no fixes.json to tell which" })) };
        self.now(&format!("{}: it won, but hurt another kind. Looking for the fix it needs.", improve::title(k)));
        let named = |x: &str| j.hurt.iter().any(|h| h == x);
        let some = j.hurt.iter().any(|h| h != improve_rules::REST);
        let list: Vec<&Case> = self.sets.practice.iter().filter(|c| c.skill == skill && improve::kind(c) != k && (named(improve::kind(c)) || !some)).collect();
        let older = self.with(skill, &if j.slid { self.first(skill)? } else { was.to_string() });
        let held = self.with(skill, text);
        let (a, b) = (self.answers(&older, &list, false, &self.seeds(0))?, self.answers(&held, &list, false, &self.seeds(0))?);
        let right = |r: &Rows, c: &Case| r[&c.id].iter().filter(|x| x.right).count();
        let broken: Vec<&Case> = list.into_iter().filter(|c| right(&a, c) > right(&b, c)).take(rules.needs.questions).collect();
        let mut seen = Seen { changed: "skill".into(), broken: broken.len(), ..Default::default() };
        for s in broken.iter().filter_map(|c| b[&c.id].iter().find(|r| !r.right)).flat_map(|r| &r.signs) {
            *seen.signs.entry(s.clone()).or_default() += 1;
        }
        if broken.len() >= rules.needs.min_broken {
            let seeds: Vec<u64> = (301..=300 + rules.needs.rounds).collect();
            let share = |arm: &Arm| self.answers(arm, &broken, false, &seeds).map(|r| { let (right, asked) = score(&r); right as f64 / asked.max(1) as f64 });
            seen.again = Some(share(&held)?);
            seen.trials.insert(SKILL_EDIT.into(), share(&older)?.max(share(&self.arm(None))?));
        }
        let said = predict(table, &rules.needs, &seen);
        Ok(json!({ "hurt": j.hurt, "broken": seen.broken, "signs": seen.signs, "again": seen.again, "trials": seen.trials, "failed": [], "label": said.fix, "said": [said.fix], "how": said.how, "problem": said.problem, "why": said.why }))
    }
    /// What a label rests on: a trial, the signs on the broken replies, or a guess.
    fn why(how: &str, why: &str) -> String {
        match how {
            "shown" => format!("shown by a trial: {why}"),
            "signs" => format!("read from the signs: {why}"),
            "guess" => format!("a guess: {why}"),
            _ => why.into(),
        }
    }
    /// How a test ended, for the record: the kinds hurt by name, and the fix.
    fn outcome(tier: Tier, needs: &Value) -> String {
        if tier != Tier::Held {
            return tier.name().into();
        }
        let hurt: Vec<String> = strings(&needs["hurt"]).iter().map(|h| improve::title(h)).collect();
        let fix = needs["label"].as_str().map_or("a fix".into(), improve::with_article);
        format!("it won, but it hurt: {}. It needs {fix} ({})", hurt.join(", "), Self::why(needs["how"].as_str().unwrap_or(""), needs["why"].as_str().unwrap_or("")))
    }
    /// The fix made on a held edit didn't get it through, so its label moves on. When nothing is left to try, it is left alone.
    fn failed(&self, k: &str, i: usize, rules: &Rules) -> Res<()> {
        let n = self.at("/points")[k]["tried"][i]["needs"].clone();
        let mut tried = strings(&n["failed"]);
        tried.extend(n["label"].as_str().map(str::to_string));
        let seen = Seen {
            changed: "skill".into(),
            broken: n["broken"].as_u64().unwrap_or(0) as usize,
            signs: n["signs"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0) as usize)).collect(),
            trials: n["trials"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_f64().unwrap_or(0.0))).collect(),
            again: n["again"].as_f64(),
            tried: tried.clone(),
        };
        let said = predict(self.sets.fixes.as_ref().unwrap_or(&Value::Null), &rules.needs, &seen);
        self.change(|r| {
            let t = &mut r["points"][k]["tried"][i];
            t["needs"]["failed"] = json!(tried);
            for (k, v) in [("label", json!(said.fix)), ("how", json!(said.how)), ("why", json!(said.why))] {
                t["needs"][k] = v;
            }
            if let (Some(f), Some(l)) = (&said.fix, t["needs"]["said"].as_array_mut()) {
                l.push(json!(f));
            }
            t["result"] = json!(match &said.fix {
                Some(f) => format!("It won, but hurt another kind, and {} didn't mend it. It needs {} ({}).", improve::with_article(tried.last().map_or("", |t| t)), improve::with_article(f), Self::why(said.how, &said.why)),
                None => {
                    t["tier"] = json!(Tier::Uncertain.name());
                    "It won, but hurt another kind, and no fix known for it helped.".to_string()
                }
            });
        })
    }
    /// A held edit that needs a skill edit gets one: the model reads what broke and mends the text, once. The mended text
    /// then takes every test as an edit of the version in use.
    fn mend(&self, k: &str, skill: &str, was: &str, i: usize, tried: &[Value], rules: &Rules) -> Res<()> {
        let (t, all) = (&tried[i], self.sets.practice.iter().collect::<Vec<_>>());
        let text = t["file"].as_str().unwrap_or("");
        let hurt = strings(&t["needs"]["hurt"]);
        let some = hurt.iter().any(|h| h != improve_rules::REST);
        let list: Vec<&Case> = all.iter().filter(|c| c.skill == skill && improve::kind(c) != k && (!some || hurt.iter().any(|h| h == improve::kind(c)))).copied().collect();
        self.now(&format!("{}: mending an edit that hurt another kind.", improve::title(k)));
        let (a, b) = (self.answers(&self.with(skill, was), &list, false, &self.seeds(0))?, self.answers(&self.with(skill, text), &list, false, &self.seeds(0))?);
        let right = |r: &Rows, c: &Case| r[&c.id].iter().filter(|x| x.right).count();
        let mut wrong: Vec<&Case> = list.into_iter().filter(|c| b[&c.id].iter().any(|r| !r.right)).collect();
        // What broke first.
        wrong.sort_by_key(|c| right(&a, c) <= right(&b, c));
        let names: Vec<String> = hurt.iter().map(|h| improve::title(h)).collect();
        let made = if wrong.is_empty() { Err("no practice question shows the harm".to_string()) } else { self.edit(&names.join(", "), skill, text, &wrong, &b, tried, &all)? };
        match made {
            Ok((edit, new)) => self.change(|r| {
                r["points"][k]["tried"][i]["mending"] = json!(true);
                r["points"][k]["trying"] = json!({ "edit": format!("{}\n{edit}", t["edit"].as_str().unwrap_or("")), "text": new, "from": key(&[was.trim()]), "mends": i });
            }),
            Err(why) => {
                eprintln!("{}: no usable mend: {why}", improve::title(k));
                self.change(|r| r["points"][k]["tried"][i]["mending"] = json!(true))?;
                self.failed(k, i, rules)
            }
        }
    }

    /// Looks for a kind that fell along the kept versions, from answers they gave to this hidden set already. That kind, and
    /// one that looks behind the first version, comes first among the weak points; nothing is undone for it.
    fn trend(&self, skill: &str, rules: &Rules, low: &[String]) -> Res<()> {
        let kept: Vec<HashMap<String, Row>> = self.at("/kept")[skill].as_array().into_iter().flatten().map(|v| rows_of(&std::fs::read_to_string(self.work(&self.with(skill, v["text"].as_str().unwrap_or("")), true)).unwrap_or_default())).collect();
        let most = rules.aim_rounds.iter().sum::<u64>().max(rules.other_rounds.iter().sum::<u64>() + rules.first_rounds);
        let (mut front, mut checks) = (low.to_vec(), Vec::new());
        let list = self.hidden(skill);
        let mut kinds: Vec<&str> = list.iter().map(|c| improve::kind(c)).collect();
        kinds.sort();
        kinds.dedup();
        for k in kinds {
            // The versions that answered every question of the kind.
            let of: Vec<(usize, Vec<Mark>)> = kept.iter().enumerate().filter_map(|(i, rows)| {
                Some((i, list.iter().filter(|c| improve::kind(c) == k).map(|c| {
                    let l: Vec<&Row> = (1..=most).filter_map(|s| rows.get(&mark(c, s))).collect();
                    let new = [l.iter().filter(|r| r.right).count() as u64, l.len() as u64, 0];
                    (!l.is_empty()).then(|| Mark { q: key(&[&c.line]), kind: k.into(), group: c.group.clone(), old: [0; 3], new })
                }).collect::<Option<Vec<Mark>>>()?))
            }).collect();
            let (at, marks): (Vec<usize>, Vec<Vec<Mark>>) = of.into_iter().unzip();
            for (k, i, c) in improve_rules::trend(&marks, rules.trend_p) {
                checks.push((format!("{k}, from version {} on", at[i] + 1), c));
                if !front.contains(&k) {
                    front.push(k);
                }
            }
        }
        self.change(|r| r["front"][skill] = json!(front))?;
        if !checks.is_empty() {
            self.told(&format!("trend-{skill}"), "Falling along the kept versions", None, &Judged { checks, ..Default::default() })?;
        }
        Ok(())
    }

    /// The first checks: the app against itself with other seeds, which must not pass, then skills off against on.
    fn check(&self, rules: &Rules) -> Res<()> {
        let k = improve::check_key(&self.id(), &self.sets);
        if self.at("/check/key") != json!(k) {
            self.change(|r| r["check"] = json!({ "key": k }))?;
        }
        let all: Vec<&Case> = self.sets.practice.iter().collect();
        let on = self.arm(Some(improve::own_skills(self.home)));
        self.now("First checks, the app against itself.");
        let mut last = self.answers(&on, &all, false, &self.seeds(0))?;
        let (right, asked) = last.values().flatten().fold((0, 0), |n, r| (n.0 + usize::from(r.right), n.1 + 1));
        let easy = right * 10 > asked * 9;
        let (mut won, mut rerun) = (0, String::new());
        for turn in 1..=2 {
            let again = self.answers(&on, &all, false, &self.seeds(turn))?;
            let c = compare(&Self::marks(&all, &last, &again));
            if rerun.is_empty() {
                rerun = format!("Asked again with nothing changed, {} of {} questions broke and {} came right.", c.broke, c.questions, c.fixed);
            }
            if !ahead(&c, improve_rules::CLEAR) && !behind(&c, improve_rules::CLEAR) {
                break;
            }
            won += 1;
            last = again;
        }
        self.now("First checks, skills off against on.");
        let off = self.arm(None);
        let mut says = format!("Skills off against on, practice: {}", sentence(&summary(&self.versus(&off, &on, &all, false, &self.seeds(0))?)));
        let mut skills: Vec<&str> = self.sets.hidden.iter().map(|c| c.skill.as_str()).collect();
        skills.dedup();
        if let ([skill], true) = (&skills[..], won < 2) {
            if self.look(rules, &off, &on, skill, "/check")? {
                self.now("First checks, skills off against on, the hidden test.");
                let j = improve_rules::judge(rules, self.versus(&off, &on, &self.hidden(skill), true, &(1..=improve::CHECK_ROUNDS).collect::<Vec<_>>())?);
                self.told("skills", "Skills off against on", None, &j)?;
                says += &format!(" Hidden test: {}.", if j.tier == Tier::Active { "better with skills" } else { j.tier.name() });
            }
        }
        if won == 2 {
            says = format!("The app differed from itself twice, so the test can't be trusted. {says}");
        }
        if easy {
            says = format!("More than 90% of the practice answers are already right, so the questions are too easy. {says}");
        }
        eprintln!("{says}");
        self.change(|r| r["check"] = json!({ "key": k, "done": true, "broken": won == 2, "easy": easy, "rerun": rerun, "says": says, "at": js::now_ms() as i64 }))
    }

    fn base(&self, skill: &str) -> Res<String> {
        improve::base(self.home, &self.record.lock().unwrap(), &improve::read(self.home, "choices.json"), skill).ok_or(format!("no skill named {skill}"))
    }
    /// A weak point's practice questions.
    fn practice(&self, k: &str) -> Vec<&Case> {
        self.sets.practice.iter().filter(|c| improve::kind(c) == k).collect()
    }

    /// Scores every weak point with the present text. A finished one opens again only when the model, the app or the
    /// questions changed and it now gets at least `FELL` fewer right.
    fn measure(&self) -> Res<()> {
        let is = improve::checks(&self.id(), &self.sets);
        let out = improve::read(self.home, "choices.json")["out"].clone();
        for (k, skill) in improve::kinds(&self.sets) {
            let p = self.at("/points")[k].clone();
            let done = improve::finished(p["state"].as_str().unwrap_or(""));
            // An open one keeps its score while others are worked on; its own turn asks again on the version of then.
            if p["for"] == json!(is) || out.as_array().is_some_and(|l| l.contains(&json!(k))) || skill_file(self.home, skill).is_none() {
                continue;
            }
            self.now("Finding the weak points.");
            let old = self.with(skill, &self.base(skill)?);
            let rows = self.answers(&old, &self.practice(k), false, &self.seeds(0))?;
            let (right, asked) = score(&rows);
            let rounds = self.seeds(0).len() as f64;
            let was = p["right"].as_f64().unwrap_or(0.0) / p["asked"].as_f64().unwrap_or(1.0).max(1.0) * asked as f64;
            let little = ((asked - right) as f64) < WORTH * rounds;
            let worse = was - right as f64 >= FELL * rounds;
            self.change(|r| {
                let q = &mut r["points"][k];
                if !q.is_object() {
                    *q = json!({ "tried": [], "since": 0 });
                }
                q["skill"] = json!(skill);
                q["right"] = json!(right);
                q["asked"] = json!(asked);
                q["for"] = json!(is);
                if done && !worse {
                    return;
                }
                if done {
                    // Three new edits; the old ones stay known, so none is tried twice.
                    q["since"] = json!(q["tried"].as_array().map_or(0, Vec::len));
                    q["trying"] = Value::Null;
                }
                q["state"] = json!(if little { "nothing wrong" } else { "open" });
            })?;
        }
        Ok(())
    }

    /// One weak point: small edits to its skill, each tried on the questions it got wrong, then on practice, then on the
    /// hidden test. A promising edit comes first once there are hidden questions it hasn't met.
    fn point(&self, k: &str, skill: &str, rules: &Rules) -> Res<()> {
        let name = improve::title(k);
        let practice = self.practice(k);
        let was = self.base(skill)?;
        let old = self.with(skill, &was);
        let from = key(&[was.trim()]);
        let seeds = self.seeds(0);
        self.first(skill)?;
        loop {
            let me = self.at("/points")[k].clone();
            let is = improve::checks(&self.id(), &self.sets);
            if let Some(i) = improve::due(&me, &is, &self.sets, rules) {
                if !self.again(k, skill, &was, i, &me["tried"][i], rules)? || improve::finished(self.at("/points")[k]["state"].as_str().unwrap_or("")) && improve::due(&self.at("/points")[k], &is, &self.sets, rules).is_none() {
                    return Ok(());
                }
                continue;
            }
            let tried = me["tried"].as_array().cloned().unwrap_or_default();
            if let Some(i) = tried.iter().position(|t| t["tier"] == Tier::Held.name() && t["needs"]["label"] == SKILL_EDIT && t["mending"].is_null() && t["mends"].is_null() && t["was"].as_str().is_some_and(|w| w.trim() == was.trim())).filter(|_| me["trying"].is_null()) {
                self.mend(k, skill, &was, i, &tried, rules)?;
                continue;
            }
            // An edit a stopped run was still trying is carried on with, not written again.
            let t = &me["trying"];
            let going = match (t["edit"].as_str(), t["text"].as_str()) {
                (Some(e), Some(x)) if t["from"] == json!(from) => Some((e.to_string(), x.to_string())),
                _ => None,
            };
            let used = tried.len() - (me["since"].as_u64().unwrap_or(0) as usize).min(tried.len());
            if used >= TRIES && going.is_none() {
                eprintln!("{name}: no edit helped, so it needs lessons.");
                return self.change(|r| {
                    r["points"][k]["state"] = json!("needs lessons");
                    r["points"][k]["trying"] = Value::Null;
                });
            }
            let try_ = format!("{name}, edit {}", used + 1);
            self.now(&format!("{try_}."));
            let rows = self.answers(&old, &practice, false, &seeds)?;
            let (right, asked) = score(&rows);
            let little = ((asked - right) as f64) < WORTH * seeds.len() as f64;
            self.change(|r| {
                let p = &mut r["points"][k];
                p["right"] = json!(right);
                p["asked"] = json!(asked);
                if little {
                    p["state"] = json!("nothing wrong");
                    p["trying"] = Value::Null;
                }
            })?;
            if little {
                return Ok(());
            }
            let all_right = |c: &&&Case| rows[&c.id].iter().all(|r| r.right);
            let wrong: Vec<&Case> = practice.iter().filter(|c| !all_right(c)).copied().collect();
            // How an edit ended. One that may still be of use is kept whole.
            let mends = t["mends"].as_u64().map(|i| i as usize);
            let ended = |edit: &str, text: &str, why: String, tier: Option<Tier>, practice: Value, needs: Value| {
                eprintln!("{try_}: {why}");
                self.change(|r| {
                    if let Some(i) = mends.filter(|_| tier == Some(Tier::Active)) {
                        let t = &mut r["points"][k]["tried"][i];
                        t["tier"] = json!("mended");
                        t["needs"]["worked"] = json!(SKILL_EDIT);
                    }
                    let mut t = json!({ "edit": edit, "text": key(&[text.trim()]), "result": why, "parent": from, "practice": practice, "at": js::now_ms() as i64 });
                    if mends.is_some() {
                        t["mends"] = json!(mends);
                    }
                    if !needs.is_null() {
                        t["needs"] = needs;
                    }
                    if let Some(tier) = tier {
                        t["tier"] = json!(tier.name());
                        t["change"] = json!(change_id(&was, text));
                        t["met"] = json!([self.sets.hidden_id]);
                        if tier != Tier::Worse {
                            t["was"] = json!(was);
                            t["file"] = json!(text);
                        }
                    }
                    if let Some(l) = r["points"][k]["tried"].as_array_mut() {
                        l.push(t);
                    }
                    r["points"][k]["trying"] = Value::Null;
                })?;
                // A promising mend may still get there.
                match mends {
                    Some(i) if ![Some(Tier::Active), Some(Tier::Promising)].contains(&tier) => self.failed(k, i, rules),
                    _ => Ok(()),
                }
            };
            let (edit, text) = match going {
                Some(x) => x,
                None => match self.edit(&name, skill, &was, &wrong, &rows, &tried, &self.sets.practice.iter().collect::<Vec<_>>())? {
                    Ok((edit, text)) => {
                        self.change(|r| r["points"][k]["trying"] = json!({ "edit": edit, "text": text, "from": from }))?;
                        (edit, text)
                    }
                    Err(why) => {
                        ended("", "", format!("No usable edit: {why}"), None, Value::Null, Value::Null)?;
                        continue;
                    }
                },
            };
            let new = self.with(skill, &text);
            // The quick try: what it got wrong, and as many it got right.
            let mut quick = wrong.clone();
            quick.extend(practice.iter().filter(all_right).copied().take(wrong.len()));
            let gain = |m: &[Mark]| m.iter().map(|m| m.new[0] as f64 - m.old[0] as f64).sum::<f64>() / seeds.len() as f64;
            let q = self.versus(&old, &new, &quick, false, &seeds)?;
            if gain(&q) < WORTH {
                ended(&edit, &text, format!("Quick try: {}", sentence(&summary(&q))), None, summary(&q), Value::Null)?;
                continue;
            }
            self.now(&format!("{try_}, the practice test."));
            let p = self.versus(&old, &new, &practice, false, &seeds)?;
            let sum = summary(&p);
            if gain(&p) < rules.part_net || improve_rules::too_long(&p, rules) {
                ended(&edit, &text, format!("Practice: {}{}", sentence(&sum), if improve_rules::too_long(&p, rules) { " Its answers are too long." } else { "" }), None, sum, Value::Null)?;
                continue;
            }
            let none = gain(&self.versus(&new, &self.arm(None), &practice, false, &seeds)?);
            if none >= rules.part_net {
                ended(&edit, &text, format!("Practice: with no skill at all it gets {none} more right in a round."), None, sum, Value::Null)?;
                continue;
            }
            self.now(&format!("{try_}, the hidden test."));
            let Some(j) = self.secret(rules, &old, &new, skill, k, &change_id(&was, &text), &format!("/points/{k}/trying"))? else { return Ok(()) };
            let tier = j.tier;
            let needs = if tier == Tier::Held { self.needs(rules, skill, k, &was, &text, &j)? } else { Value::Null };
            ended(&edit, &text, format!("Passed practice. Hidden test: {}.", Self::outcome(tier, &needs)), Some(tier), sum.clone(), needs)?;
            if tier == Tier::Active {
                self.found(k, skill, &was, &edit, &text, &sum)?;
                return self.trend(skill, rules, &j.low);
            }
        }
    }

    /// Another test for a promising edit, on hidden questions it hasn't met, judged on all its answers together. When the
    /// version it was made on has moved on, the edit is made again on the present one and tested afresh. False: the hidden
    /// set is worn out.
    fn again(&self, k: &str, skill: &str, was: &str, i: usize, t: &Value, rules: &Rules) -> Res<bool> {
        let (name, edit) = (improve::title(k), t["edit"].as_str().unwrap_or(""));
        let (its, text) = (t["was"].as_str().unwrap_or(""), t["file"].as_str().unwrap_or(""));
        let end = |tier: &str, says: String| self.change(|r| {
            let t = &mut r["points"][k]["tried"][i];
            t["tier"] = json!(tier);
            t["result"] = json!(says);
        });
        if its.trim() != was.trim() {
            return match crate::skill_versions::without(was, text, its) {
                Some(new) => self.change(|r| {
                    r["points"][k]["tried"][i]["tier"] = json!("made again");
                    r["points"][k]["state"] = json!("open");
                    r["points"][k]["trying"] = json!({ "edit": edit, "text": new, "from": key(&[was.trim()]) });
                }),
                None => end("uncertain", "Promising, but the version it was made on has moved on and it no longer fits.".into()),
            }.map(|_| true);
        }
        self.now(&format!("{name}, another test of a promising edit."));
        let Some(j) = self.secret(rules, &self.with(skill, its), &self.with(skill, text), skill, k, &change_id(its, text), &format!("/points/{k}/tried/{i}"))? else { return Ok(false) };
        let met = t["met"].as_array().map_or(0, Vec::len) + 1;
        let mut tier = j.tier;
        if tier == Tier::Promising && met > rules.more_tests {
            tier = Tier::Uncertain;
        }
        let needs = if tier == Tier::Held { self.needs(rules, skill, k, was, text, &j)? } else { Value::Null };
        end(tier.name(), format!("Passed practice. Hidden test, {met} times: {}.", Self::outcome(tier, &needs)))?;
        if !needs.is_null() {
            self.change(|r| r["points"][k]["tried"][i]["needs"] = needs)?;
        }
        self.change(|r| if let Some(l) = r["points"][k]["tried"][i]["met"].as_array_mut() { l.push(json!(self.sets.hidden_id)) })?;
        if tier == Tier::Active {
            self.found(k, skill, was, edit, text, &t["practice"])?;
            self.trend(skill, rules, &j.low)?;
        }
        Ok(true)
    }

    /// A kept change goes into use with the next new chat (improve.rs `go_live`; the run itself never touches a skill). One for
    /// the same skill that still waits is taken up into it: the edit was
    /// made on top of that text and tested against it.
    fn found(&self, k: &str, skill: &str, was: &str, edit: &str, text: &str, practice: &Value) -> Res<()> {
        eprintln!("{}: a better version, for use from the next new chat. Practice: {}", improve::title(k), sentence(practice));
        let step = json!({ "k": k, "point": improve::title(k), "edit": edit, "practice": practice, "text": text, "change": change_id(was, text) });
        self.propose(skill, text, |steps| steps.push(step))?;
        self.change(|r| {
            r["points"][k]["state"] = json!("found");
            r["points"][k]["trying"] = Value::Null;
            // The line of kept versions, for the look back.
            let l = &mut r["line"][skill];
            if l["now"].as_str() != Some(was.trim()) {
                *l = json!({ "proven": was, "kept": [], "new": 0 });
            }
            l["now"] = json!(text.trim());
            l["new"] = json!(l["new"].as_u64().unwrap_or(0) + 1);
            if let Some(kept) = l["kept"].as_array_mut() {
                kept.push(json!({ "k": k, "text": key(&[text.trim()]) }));
            }
            // Every kept version since the first, for the trend. One made on an older version leaves the later ones out.
            if let Some(all) = r["kept"][skill].as_array_mut() {
                all.truncate(all.iter().rposition(|v| v["text"].as_str().is_some_and(|t| t.trim() == was.trim())).map_or(all.len(), |i| i + 1));
                all.push(json!({ "k": k, "text": text }));
            }
        })
    }

    /// Leaves `text` for the app to put in use, in place of what waits for the same skill; `f` changes that one's steps.
    fn propose(&self, skill: &str, text: &str, f: impl FnOnce(&mut Vec<Value>)) -> Res<()> {
        let live = skill_file(self.home, skill).ok_or(format!("no skill named {skill}"))?;
        let choices = improve::read(self.home, "choices.json");
        self.change(|r| {
            let before = improve::waiting(r, &choices).into_iter().rev().find(|p| p["skill"] == skill && p["was"].as_str().is_some_and(|w| w.trim() == live.trim()));
            let id = key(&[skill, text.trim(), &js::now_ms().to_string()]);
            let mut steps = before.as_ref().and_then(|b| b["steps"].as_array().cloned()).unwrap_or_default();
            f(&mut steps);
            if let (Some(b), Some(l)) = (&before, r["proposals"].as_array_mut()) {
                l.retain(|p| p["id"] != b["id"]);
            }
            for s in &steps {
                if let Some(p) = s["k"].as_str().and_then(|k| r["points"].get_mut(k)) {
                    p["proposal"] = json!(id);
                }
            }
            if text.trim() == live.trim() {
                return;
            }
            let title = skills::parse(&live).map_or(skill.to_string(), |s| s.title);
            if let Some(l) = r["proposals"].as_array_mut() {
                l.push(json!({ "id": id, "skill": skill, "title": title, "rules": improve_rules::VERSION, "was": live, "text": text, "steps": steps, "at": js::now_ms() as i64 }));
            }
        })
    }

    /// Small harms no single test shows can add up. So after every few kept changes the present version is compared with the
    /// last one proven good, on the whole hidden set, once, with a seed neither has met: the kept answers got the changes in, so
    /// they flatter the present one. No new change, so it doesn't wear the set out. Clearly worse: back to that one.
    fn look_back(&self, rules: &Rules) -> Res<()> {
        for (skill, l) in self.at("/line").as_object().cloned().unwrap_or_default() {
            let (proven, now) = (l["proven"].as_str().unwrap_or("").to_string(), self.base(&skill)?);
            if (l["new"].as_u64().unwrap_or(0) as usize) < rules.look_back || l["now"].as_str() != Some(now.trim()) || self.hidden(&skill).is_empty() {
                continue;
            }
            self.now("Looking back: the present version against the last one proven good.");
            let n = self.at("/looks")[&skill].as_u64().unwrap_or(0);
            let seeds = [1001 + n];
            let marks = self.versus(&self.with(&skill, &proven), &self.with(&skill, &now), &self.hidden(&skill), true, &seeds)?;
            let c = compare(&marks);
            let (better, worse) = (ahead(&c, improve_rules::CLEAR), behind(&c, improve_rules::CLEAR));
            let tier = if better { Tier::Active } else if worse { Tier::Worse } else { Tier::Uncertain };
            self.told(&format!("back-{}", change_id(&proven, &now)), "Looking back over the kept changes", None, &Judged { tier, checks: vec![("all together".into(), c)], marks, ..Default::default() })?;
            self.change(|r| r["looks"][&skill] = json!(n + 1))?;
            if !worse {
                self.change(|r| {
                    let l = &mut r["line"][&skill];
                    l["new"] = json!(0);
                    if better {
                        l["proven"] = json!(now);
                        l["kept"] = json!([]);
                    }
                })?;
                continue;
            }
            eprintln!("Looking back: the kept changes together made answers worse, so they are taken back.");
            let gone = l["kept"].as_array().cloned().unwrap_or_default();
            self.propose(&skill, &proven, |steps| {
                match steps.iter().position(|s| s["text"].as_str().is_some_and(|t| t.trim() == proven.trim())) {
                    Some(i) => steps.truncate(i + 1),
                    // Some of them are in use already: going back is a change like any other.
                    None => *steps = vec![json!({ "point": "Looking back", "edit": "Back to the version from before the last kept changes: together they made answers worse.", "practice": Value::Null, "text": proven, "back": true })],
                }
            })?;
            self.change(|r| {
                for g in &gone {
                    let p = &mut r["points"][g["k"].as_str().unwrap_or("")];
                    for t in p["tried"].as_array_mut().into_iter().flatten().filter(|t| t["text"] == g["text"]) {
                        t["tier"] = json!("taken back");
                        t["result"] = json!("Kept at first. Taken back later: with the changes after it, answers got worse.");
                    }
                    p["state"] = json!("open");
                    p["proposal"] = Value::Null;
                }
                if let Some(l) = r["line"].as_object_mut() {
                    l.remove(&skill);
                }
                if let Some(all) = r["kept"][&skill].as_array_mut() {
                    all.truncate(all.iter().rposition(|v| v["text"].as_str().is_some_and(|t| t.trim() == proven.trim())).map_or(1, |i| i + 1));
                }
            })?;
        }
        Ok(())
    }

    /// The model reads its wrong practice answers and changes at most `CHANGES` lines of the guide: (the edit in words, the
    /// whole new file), or why nothing usable came of it.
    fn edit(&self, point: &str, skill: &str, was: &str, wrong: &[&Case], rows: &Rows, tried: &[Value], practice: &[&Case]) -> Res<Result<(String, String), String>> {
        let old = skills::parse(was).ok_or("the skill can't be read")?;
        let first = skills::parse(&self.first(skill)?).map_or(0, |s| s.body.chars().count());
        let grown = first > 0 && old.body.chars().count() as f64 >= GROWN * first as f64;
        let cut = |s: &str, n: usize| -> String { let c: Vec<char> = s.trim().chars().collect(); if c.len() <= n { c.iter().collect() } else { format!("{} [...] {}", c[..n / 2].iter().collect::<String>(), c[c.len() - n / 2..].iter().collect::<String>()) } };
        // Each edit sees other wrong answers first.
        let from = tried.len() * SHOWN % wrong.len().max(1);
        let shown: Vec<String> = wrong.iter().cycle().skip(from).take(SHOWN.min(wrong.len())).map(|c| {
            let a = rows[&c.id].iter().find(|r| !r.right).map_or("", |r| r.answer.as_str());
            format!("Question:\n{}\n\nThe answer given (wrong):\n{}\n\nHow it is marked:\n{}", cut(c.question(), 1200), cut(a, 1200), c.check.as_ref().unwrap_or(&Value::Null))
        }).collect();
        let before: Vec<String> = tried.iter().filter(|t| t["edit"] != "").map(|t| {
            let n = |k: &str| t["practice"][k].as_u64().unwrap_or(0);
            let practice = if t["practice"].is_object() { format!(" On the practice questions it fixed {} and broke {}.", n("fixed"), n("broke")) } else { String::new() };
            format!("{}\nResult: {}{practice}", t["edit"].as_str().unwrap_or(""), t["result"].as_str().unwrap_or(""))
        }).collect();
        let before = if before.is_empty() { String::new() } else { format!("\n\nChanges already tried. Don't try them again:\n\n{}", before.join("\n\n")) };
        let lines: Vec<String> = old.body.lines().enumerate().map(|(i, l)| format!("{}: {l}", i + 1)).collect();
        let ask = format!(
            "You are improving a short guide that an assistant reads before each job. The guide's subject: {} ({}).\n\nThe guide now, with line numbers:\n{}\n\nThe weak point to fix: {point}. Questions of this kind it got wrong with the guide ({} in all, some shown):\n\n{}{before}\n\nWork out what goes wrong in general, then make at most {CHANGES} small changes to the guide that prevent it. Say how to work; put in no facts, no answers and nothing about these particular questions, since it is tested on others too. Plain words, one short line each.\n\nReply with the changes only, one on each line, in this form:\n{}",
            old.title, old.description, lines.join("\n"), wrong.len(), shown.join("\n\n---\n\n"),
            if grown { "REMOVE 5\nThe guide has grown long, so this time only take lines out." } else { "ADD: - the new line\nREPLACE 3: - the new line 3\nREMOVE 5" }
        );
        let mut why = String::new();
        for draw in 0..3 {
            let model = self.model();
            let mut body = request::body(&request::Ask { model: &model, messages: &[json!({ "role": "user", "content": ask })], tools: &[], loaded_ctx: Some(self.ctx / 2), think: Think::Low, coding: false, one_slot: true, lc: None, presets: None }).map_err(|e| format!("{e:?}"))?;
            body["seed"] = json!(tried.len() * 3 + draw + 1);
            let said = self.slot(|door| stream::chat(door.port, &body.to_string(), &Wait::default(), &AtomicBool::new(false), &mut |_| {}).map(|o| o.content).map_err(|e| format!("The edit couldn't be written: {e:?}")))?;
            match apply(&old.body, &said).and_then(|x| if grown && x.0.lines().any(|l| !l.starts_with("Removed:")) { Err("the guide has grown long, so an edit may only take lines out".into()) } else { Ok(x) }).and_then(|(words, body)| Ok((words, new_file(was, &body, practice)?))) {
                Ok((words, text)) if !tried.iter().any(|t| t["edit"] == json!(words) || t["text"] == json!(key(&[text.trim()]))) => return Ok(Ok((words, text))),
                Ok(_) => why = "it was tried before".into(),
                Err(e) => why = e,
            }
        }
        Ok(Err(why))
    }

    /// Lessons for the weak points no edit fixed: every question of theirs, each kept or set aside as it is worked out.
    fn lessons(&self) -> Res<()> {
        let list = improve::stack(&self.cfg, self.home, &self.sets);
        let todo = improve::lesson_questions(&self.id(), &self.record.lock().unwrap(), &self.sets, &list);
        let tests = lessons::Tests::new(&self.cfg, self.sets.practice.iter().chain(&self.sets.hidden).map(Case::question));
        let what = format!("Lessons, {} questions, {} times each.", todo.len(), lessons::ASKS);
        self.now(&what);
        let (next, done, failed) = (AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(Vec::<String>::new()));
        let one = || {
            while let Some(c) = todo.get(next.fetch_add(1, Ordering::SeqCst)).filter(|_| failed.lock().unwrap().is_empty()) {
                if let Err(e) = self.lesson(c, &tests) {
                    failed.lock().unwrap().push(e);
                }
                self.say("running", &format!("{what} {} done.", done.fetch_add(1, Ordering::SeqCst) + 1));
            }
        };
        std::thread::scope(|s| (0..self.slots).for_each(|_| { s.spawn(one); }));
        failed.into_inner().unwrap().into_iter().next().map_or(Ok(()), Err)
    }

    /// One lesson question, asked `ASKS` times with the skill's present text.
    fn lesson(&self, c: &Case, tests: &lessons::Tests) -> Res<()> {
        let (model, kind) = (self.model(), improve::kind(c));
        let id = self.id();
        let end = |what: &str| self.change(|r| r["lessons"][key(&[&id, &c.line])] = json!({ "id": c.id, "is": what }));
        if tests.has(c.question()) {
            return end("a test question, never a lesson");
        }
        let arm = self.with(&c.skill, &self.base(&c.skill)?);
        let mut right = Vec::new();
        for seed in 1..=lessons::ASKS {
            let how = How { settings: json!({ "llamacpp": { "ctx": self.ctx } }), model: model.clone(), effort: "low".into(), ctx: self.ctx, most: Duration::from_secs(MINUTES * 60), skills: arm.skills.clone(), seed: Some(seed), whole: true, web: None };
            let r = self.slot(|door| ask_one(c, false, &how, door))?;
            let e = &r["turns"][0]["error"];
            if !e.is_null() && !e.as_str().is_some_and(|e| e.starts_with("stopped: over the time limit")) {
                return Err(format!("A question couldn't be asked: {e}"));
            }
            self.asked.fetch_add(1, Ordering::SeqCst);
            if r["right"] == true {
                right.push((r["tokens"].as_u64().unwrap_or(0), r["turns"][0].clone()));
            }
        }
        let n = right.len() as u64;
        if n == lessons::ASKS {
            return end("right every time");
        }
        if n == 0 {
            let mut l: Value = serde_json::from_str(&c.line).map_err(|e| e.to_string())?;
            l["model"] = json!(model);
            lessons::add(self.home, "needs-teacher.jsonl", &l)?;
            return end("never right");
        }
        right.sort_by_key(|x| x.0);
        let made = right.iter().map(|(_, t)| lessons::lesson(&c.id, kind, c.question(), c.check.as_ref().unwrap_or(&Value::Null), &model, t));
        let mut why = "";
        for mut l in made {
            match lessons::fault(&l) {
                None => {
                    l["right"] = json!(format!("{n} of {}", lessons::ASKS));
                    lessons::add(self.home, "lessons.jsonl", &l)?;
                    return end("a lesson");
                }
                Some(e) => why = e,
            }
        }
        end(&format!("no lesson: {why}"))
    }

    /// The whole run: the first checks, then the weak points, the worst first, each with several questions at once.
    pub fn go(&self) -> Res<()> {
        let r = self.all();
        match &r {
            Ok(()) if self.asked.load(Ordering::SeqCst) == 0 => self.say("done", "Nothing in the stack could be worked on."),
            Ok(()) => self.say("done", &format!("Everything a run could do is done. {} questions answered.", self.asked.load(Ordering::SeqCst))),
            Err(e) => self.say("failed", e),
        }
        r
    }

    fn all(&self) -> Res<()> {
        let Some(rules) = &self.sets.rules else { return Ok(()) };
        let next = || improve::stack(&self.cfg, self.home, &self.sets).into_iter().find(|i| i["state"] == "next");
        loop {
            self.look_back(rules)?;
            let Some(i) = next() else { return Ok(()) };
            if i["kind"] == "check" {
                self.check(rules)?;
                continue;
            }
            if i["kind"] == "lessons" {
                self.lessons()?;
                continue;
            }
            self.measure()?;
            // The scores may have changed which is worst, or that there is one.
            if let Some(i) = next().filter(|i| i["kind"] == "point") {
                self.point(i["point"].as_str().unwrap_or(""), i["skill"].as_str().unwrap_or(""), rules)?;
            }
        }
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}
/// What an answer is kept under: the question and the seed.
fn mark(c: &Case, seed: u64) -> String {
    key(&[&c.line, &seed.to_string()])
}
/// The answers in a work file.
fn rows_of(file: &str) -> HashMap<String, Row> {
    file.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).map(|r| (r["q"].as_str().unwrap_or("").to_string(), Row { right: r["right"] == true, tokens: r["tokens"].as_u64().unwrap_or(0), answer: r["answer"].as_str().unwrap_or("").into(), signs: strings(&r["signs"]), skills: strings(&r["skills"]) })).collect()
}

/// Right answers, and all.
fn score(rows: &Rows) -> (usize, usize) {
    rows.values().flatten().fold((0, 0), |n, r| (n.0 + usize::from(r.right), n.1 + 1))
}

/// What a change's hidden numbers are kept under: the text it was made on and the text it made.
fn change_id(was: &str, text: &str) -> String {
    key(&[was.trim(), text.trim()])
}

/// The changes a reply asks for, on the guide's lines: (the edit in words, the new guide). Err: why it can't be used.
fn apply(guide: &str, said: &str) -> Res<(String, String)> {
    let mut lines: Vec<Option<String>> = guide.lines().map(|l| Some(l.to_string())).collect();
    let (mut added, mut words) = (Vec::new(), Vec::new());
    for l in said.lines().map(|l| l.trim().trim_matches('*').trim()) {
        let (head, text) = l.split_once(':').map_or((l, ""), |(h, t)| (h.trim(), t.trim()));
        let mut parts = head.split_whitespace();
        let (verb, n) = (parts.next().unwrap_or("").to_uppercase(), parts.next().and_then(|n| n.parse::<usize>().ok()));
        if !["ADD", "REPLACE", "REMOVE"].contains(&verb.as_str()) || parts.next().is_some() {
            continue;
        }
        if verb == "ADD" {
            if !text.is_empty() {
                words.push(format!("Added: {text}"));
                added.push(text.to_string());
            }
            continue;
        }
        let Some(line) = n.and_then(|n| lines.get_mut(n.wrapping_sub(1))).filter(|l| l.is_some()) else { return Err("it changes a line that isn't there".into()) };
        let old = line.clone().unwrap_or_default();
        if verb == "REMOVE" {
            words.push(format!("Removed: {old}"));
            *line = None;
        } else if text.is_empty() {
            return Err("it replaces a line with nothing".into());
        } else {
            words.push(format!("Replaced: {old}\nWith: {text}"));
            *line = Some(text.to_string());
        }
    }
    if words.is_empty() {
        return Err("it has no change in the form asked for".into());
    }
    if words.len() > CHANGES {
        return Err(format!("it makes {} changes", words.len()));
    }
    Ok((words.join("\n"), lines.into_iter().flatten().chain(added).collect::<Vec<_>>().join("\n")))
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
    // The run tests the model that new chats use, and holds on to it when another goes into use meanwhile.
    crate::improve_lora::renew(&b.home, &b.cfg());
    let mut cfg = b.cfg();
    cfg["improveModel"] = json!(improve::model_id(&cfg));
    let sets = improve::sets(&b.home)?;
    let nothing = !improve::stack(&cfg, &b.home, &sets).iter().any(|i| i["state"] == "next");
    let slots = improve::read(&b.home, "choices.json")["slots"].as_u64().unwrap_or(SLOTS as u64).clamp(1, 16) as usize;
    if nothing {
        return Run::new(&b.home, cfg, sets, vec![], SLOT_CTX).go();
    }
    improve::write(&b.home, "run.json", &json!({ "state": "running", "says": "Loading the model.", "at": js::now_ms() as i64 }))?;
    crate::library_facts::local_gguf(&cfg, None)?;
    let began = Instant::now();
    let engine = b.engine.trial(&cfg, b.home.agent_dir.join("improve/engine"));
    let (slots, ctx) = load(&engine, &cfg, &improve::model(&cfg), slots)?;
    eprintln!("the model loaded in {:.0} s, {slots} questions at once", began.elapsed().as_secs_f32());
    let r = doors(&format!("http://127.0.0.1:{}", engine.report().port), slots).and_then(|d| Run::new(&b.home, cfg, sets, d, ctx).go());
    engine.stop();
    r
}

/// Loads the model the way the chat does (its engine settings, guesses and memory types), with room for several
/// questions. Fewer when they don't fit: the engine may pick a smaller context itself, or run out of memory. Returns how
/// many at once, and the context each has.
pub fn load(engine: &Engine, cfg: &Value, model: &str, mut slots: usize) -> Res<(usize, u64)> {
    loop {
        let mut c = cfg.clone();
        // preArgs, since the memory types of the chat are left out once `args` is set.
        let mut pre: Vec<Value> = c["llamacpp"]["preArgs"].as_array().cloned().unwrap_or_default();
        pre.extend([json!("-np"), json!(slots.to_string())]);
        c["llamacpp"]["preArgs"] = json!(pre);
        let want = SLOT_CTX * slots as u64;
        let fit = match engine.start(&c, model, &Opts { ctx: Some(want), cpu: false, embed: false }) {
            Ok(_) => {
                let got = engine.current().and_then(|m| m.1).unwrap_or(want);
                if got >= want || slots == 1 {
                    engine.sync_refusal(&c, model);
                    eprintln!("llama-server {}", engine.report().args.join(" "));
                    return Ok((slots, SLOT_CTX.min(got / slots as u64)));
                }
                (got / SLOT_CTX) as usize
            }
            Err(e) if slots == 1 => return Err(format!("The model didn't load: {e}")),
            Err(e) => {
                eprintln!("{e}");
                slots / 2
            }
        };
        slots = fit.max(1);
        eprintln!("{} at once don't fit, so {slots}", want / SLOT_CTX);
    }
}

pub fn doors(url: &str, slots: usize) -> Res<Vec<Door>> {
    (0..slots).map(|i| Door::open(url, i)).collect()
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

    #[test]
    fn an_edit_changes_at_most_three_lines() {
        let guide = "- One.\n- Two.\n- Three.";
        let (words, new) = apply(guide, "Here are the changes:\nREPLACE 2: - Second.\n**ADD: - Four.**\nREMOVE 1").unwrap();
        assert_eq!(new, "- Second.\n- Three.\n- Four.");
        assert_eq!(words, "Replaced: - Two.\nWith: - Second.\nAdded: - Four.\nRemoved: - One.");
        for bad in ["Looks good to me.", "REMOVE 9", "REMOVE 1\nREMOVE 1", "REPLACE 1:", "ADD: a\nADD: b\nADD: c\nADD: d"] {
            assert!(apply(guide, bad).is_err(), "{bad}");
        }
    }
}
