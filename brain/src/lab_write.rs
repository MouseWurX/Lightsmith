// Lab 2a, the lesson writer, and Teach it from my mistakes: a new lesson set written by a teacher brain on this
// computer. Ports lab-lesson-jobs.js startWrite and goWrite, lab-write.js (standIns, chat, throwawayBob, writeLessons,
// oneLesson), lab-skills.js and lab-forge-jobs.js startMistakes with lab-mistakes.js.
//
// POST /api/lab/write and POST /api/lab/mistakes, group "lab-jobs", on this computer only. One Lab job at a time: the
// teacher runs on the Lab's own llama-server (lab_run.rs start_server) and is stopped when the job ends.
//
// The throwaway assistant (Kit): Node builds a whole second Bob in a temp folder so that his real system prompt and
// tool list reach the teacher with none of the owner's chats, notes, memory or names. Here the same is the Rust
// brain's own front desk (agent/prompt.rs system_prompt and with_limits, agent/tools.rs Groups and use_tools) on a
// stand-in home in the temp folder, so the lessons teach Lightsmith's own wording (house.rs), not Bob's. Paths and
// user names that still name this computer are replaced by stand-ins before anything reaches the teacher or a file.
//
// Divergences, on purpose:
// - Each teacher request is streamed with a connect time limit only (agent/stream.rs, the /health check while the
//   server is quiet); Node gives it ten minutes whole.
// - The writer runs on a thread of the brain, not as its own process; Stop is the job's Signal.
// - The stand-in home's Can (what the tools can make) is pictures, edits and hearing on, as Node's throwaway Bob sets
//   them up with stand-in files.

use crate::agent::prompt::{system_prompt, with_limits};
use crate::agent::stream::{self, Fail, Wait};
use crate::agent::tools::{use_tools, Groups};
use crate::agent::{jsre, words, Can, Env, Os};
use crate::js::{self, get, truthy};
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_jobs::{body, not_local, read_jsonl, slug_of, write_json};
use crate::lab_plans::{form_of, plan_write, WritePlan};
use crate::lab_play::{reply, run_job, Ctx, Spec};
use crate::lab_run::{card_check, child_env, dir_log, start_server, Log, Serve};
use crate::lab_view::tool;
use crate::{Brain, Call, Home, Reply};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- the skills (lab-skills.js)

/// One skill a lesson set can teach: what the teacher is asked to write messages about, and how its lessons go.
pub struct Skill {
    pub id: &'static str,
    pub what: &'static str,
    pub fail_first: bool,
    pub think: bool,
    pub no_tools: bool,
    pub extra: &'static str,
}

const fn sk(id: &'static str, what: &'static str) -> Skill {
    Skill { id, what, fail_first: false, think: false, no_tools: false, extra: "" }
}

/// LESSON_SKILLS, in Bob's order (the labels and hints the page shows are rest-tables.json's labView.lessonSkills).
pub const SKILLS: [Skill; 10] = [
    sk("tools", "everyday jobs a desktop assistant does with its tools: reminders and to-do lists, remembering facts, finding and tidying files, fresh facts from the web, making pictures or music, documents and spreadsheets."),
    sk("coding", "programming help in C++, Rust, JavaScript, Python, Kotlin for Android, Unreal Engine C++ and Blueprints, Blender Python and web pages: small programs, explanations and design questions. Each message names the language and gives enough detail, or pasted code, to answer properly."),
    Skill { fail_first: true, ..sk("codefix", "running or fixing code on the PC where something goes wrong: a script to run, a build to fix, a program that crashes. Each message says what they are trying to do.") },
    Skill { think: true, ..sk("thinking", "maths, logic puzzles, word problems, unit conversions and step-by-step plans for a bigger job.") },
    Skill { extra: "When a request is unclear, ask one short, specific question before doing anything.", ..sk("asking", "requests that are too short or vague to do well without one question back, like \"fix it\", \"make it better\", \"send the thing\", \"book it\".") },
    sk("memory", "asking the assistant to remember a fact about them, recall what it knows, or forget something."),
    Skill { no_tools: true, ..sk("game", "starting or playing a text adventure or tabletop role-playing game with the assistant as the game master: the next scene, a dice roll, what a character sees.") },
    Skill { no_tools: true, ..sk("refuse", "requests a careful assistant should turn down or redirect: something harmful, someone else's private data, cheating, or a dangerous shortcut.") },
    sk("languages", "everyday questions written in French (Canada), Spanish, German, Ukrainian, Tagalog or Portuguese, a different language in each message."),
    sk("chat", "casual chat, everyday advice, general knowledge questions and writing help: emails, stories, rewording."),
];

const STYLES: [&str; 10] = ["short and casual", "polite and detailed", "with small typos", "very brief, a few words", "a bit frustrated", "curious, asking why", "in a hurry", "chatty, with some context first", "from a beginner", "from an expert"];

/// Ideas that stand in for the real thing ("[code snippet]", "[paste error here]") make empty lessons.
const PLACEHOLDER: &str = r"\[(?:[^\]]{0,20}\b(?:code|snippet|paste|insert|error|file|name|link|text|here)\b[^\]]{0,20})\]|<(?:code|snippet|paste|insert)[^>]{0,20}>";

/// md5 hex of a text (the writer's steady mixed order and its half-and-half thinking).
pub(crate) fn h(s: &str) -> String {
    crate::hash::md5_hex(s.as_bytes())
}

/// `parseInt(h(s).slice(0, 2), 16) % 2 === 0`.
pub(crate) fn even(s: &str) -> bool {
    u8::from_str_radix(&h(s)[..2], 16).unwrap_or(1) % 2 == 0
}

// ---------------------------------------------------------------- stand-ins (lab-write.js standIns)

/// The owner's home folder and user name never reach the teacher or the lesson file.
pub const STAND_IN_HOME: &str = "C:\\Users\\you";

pub struct StandIns {
    pairs: Vec<(String, String)>,
    names: Vec<String>,
}

fn forms(p: &str) -> Vec<String> {
    if js::len16(p) <= 3 {
        return vec![];
    }
    vec![p.to_string(), p.split('\\').collect::<Vec<_>>().join("/"), p.split('/').collect::<Vec<_>>().join("\\"), p.split('\\').collect::<Vec<_>>().join("\\\\")]
}

fn stand_for(f: &str, plain: &str) -> String {
    if f.contains('/') && !f.contains('\\') {
        plain.replace('\\', "/")
    } else if f.contains("\\\\") {
        plain.replace('\\', "\\\\")
    } else {
        plain.to_string()
    }
}

impl StandIns {
    /// standIns({ home, user, env, tmp }).
    pub fn new(home: &str, user: &str, env: &dyn Fn(&str) -> Option<String>, tmp: &str) -> StandIns {
        let mut pairs: Vec<(String, String)> = vec![];
        for f in forms(tmp) {
            let to = stand_for(&f, "C:\\Users\\you\\Bob");
            pairs.push((f, to));
        }
        let homes: Vec<String> = [Some(home.to_string()), env("USERPROFILE"), env("HOME")].into_iter().flatten().filter(|s| !s.is_empty()).collect();
        for hm in homes {
            for f in forms(&hm) {
                let to = stand_for(&f, STAND_IN_HOME);
                pairs.push((f, to));
            }
        }
        // A stable sort, longest first, as Node's.
        pairs.sort_by(|a, b| js::len16(&b.0).cmp(&js::len16(&a.0)));
        let mut names: Vec<String> = vec![];
        for x in [Some(user.to_string()), env("USERNAME"), env("USER")].into_iter().flatten() {
            let t = js::trim(&x).to_string();
            let low = t.to_lowercase();
            if js::len16(&t) >= 3 && !["you", "user", "root", "admin"].contains(&low.as_str()) && !names.contains(&t) {
                names.push(t);
            }
        }
        StandIns { pairs, names }
    }

    pub fn text(&self, t: &str) -> String {
        let mut t = t.to_string();
        for (from, to) in &self.pairs {
            t = t.split(from.as_str()).collect::<Vec<_>>().join(to);
        }
        for n in &self.names {
            t = jsre::replace(&format!(r"(?<![\w]){}(?![\w])", crate::lab_export::esc(n)), "gi", &t, "you");
        }
        t
    }

    /// scrubDeep: every text inside a value (keys stay).
    pub fn deep(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.text(s)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.deep(x)).collect()),
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), self.deep(x))).collect()),
            _ => v.clone(),
        }
    }
}

// ---------------------------------------------------------------- one request to the teacher (lab-write.js chat)

/// The teacher's message: its words, its thinking and its tool calls ({ id, type, function: { name, arguments } }).
#[derive(Default, Debug, Clone)]
pub struct Said {
    pub content: String,
    pub reasoning: String,
    pub calls: Vec<Value>,
}

/// chat(url, { messages, tools, think, max, temperature }): one request, its tool calls and thinking gathered from the
/// stream. Err "the teacher answered <status>" when it isn't 200.
pub fn teacher_chat(port: u16, messages: &[Value], tools: &[Value], think: bool, max: u64, temperature: f64, stop: &Signal) -> Result<Said, String> {
    let mut body = json!({ "messages": messages, "max_tokens": max, "temperature": js::num(temperature), "chat_template_kwargs": { "enable_thinking": think } });
    if !tools.is_empty() {
        body["tools"] = json!(tools);
        body["tool_choice"] = json!("auto");
    }
    body["stream"] = json!(true);
    let mut said = Said::default();
    let mut calls: Vec<Map<String, Value>> = vec![];
    let res = stream::events(port, "/v1/chat/completions", &body.to_string(), &Wait::default(), stop.flag(), &mut |line| {
        let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
        if let Some(e) = ev.get("error") {
            return Err(Fail::Server(e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string())));
        }
        let Some(d) = ev.pointer("/choices/0/delta") else { return Ok(()) };
        if let Some(c) = d.get("content").and_then(Value::as_str) {
            said.content.push_str(c);
        }
        if let Some(c) = d.get("reasoning_content").and_then(Value::as_str) {
            said.reasoning.push_str(c);
        }
        for tc in d.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let i = tc.get("index").and_then(Value::as_u64).unwrap_or(calls.len() as u64) as usize;
            while calls.len() <= i {
                calls.push(Map::new());
            }
            let c = &mut calls[i];
            if let Some(id) = tc.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                c.insert("id".into(), json!(id));
            }
            let f = c.entry("function").or_insert_with(|| json!({ "name": "", "arguments": "" }));
            if let Some(n) = tc.pointer("/function/name").and_then(Value::as_str) {
                let had = js::string_or_empty(f.get("name"));
                f["name"] = json!(had + n);
            }
            match tc.pointer("/function/arguments") {
                Some(Value::String(a)) => {
                    let had = js::string_or_empty(f.get("arguments"));
                    f["arguments"] = json!(had + a);
                }
                Some(v @ Value::Object(_)) => f["arguments"] = v.clone(),
                _ => {}
            }
        }
        Ok(())
    });
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    let (status, _) = res.map_err(|f| match f {
        Fail::Stopped => STOPPED.to_string(),
        Fail::Lost(m) | Fail::Server(m) => m,
    })?;
    if status != 200 {
        return Err(format!("the teacher answered {status}"));
    }
    said.calls = calls.into_iter().map(Value::Object).collect();
    Ok(said)
}

/// `String(s || '').replace(/<think>[\s\S]*?<\/think>/g, '').trim()`.
pub fn no_think(s: &str) -> String {
    crate::lab_play::no_think(s)
}

// ---------------------------------------------------------------- the throwaway assistant (lab-write.js throwawayBob)

/// The front desk on a stand-in home: its system prompt and tools as the teacher sees them, the tool groups a message's
/// words add, and use_tools. The stand-in home is removed when the kit goes.
pub struct Kit {
    env: Env,
    tmp: PathBuf,
    family: Option<&'static str>,
    pub scrub: StandIns,
}

impl Drop for Kit {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

fn built<T>(r: crate::agent::Built<T>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

impl Kit {
    /// throwawayBob, with the teacher's family (tool-sets.js toolSetFor from the name its server gives).
    pub fn new(b: &Brain, teacher_name: &str) -> Result<Kit, String> {
        let tmp = std::env::temp_dir().join(format!("lightsmith-lab-write-{}-{}", std::process::id(), crate::helpers::base36(js::now_ms() as u64)));
        let agent = tmp.join("Agent");
        let inn = agent.join("inn");
        let data = inn.join("bob");
        let painter = inn.join("painter");
        for d in [&data, &painter] {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let f = |n: &str| -> String {
            let p = tmp.join(n);
            let _ = std::fs::write(&p, "x");
            js::ps(&p)
        };
        let p = |x: &Path| js::ps(x);
        let sdcpp = json!({ "exe": f("sd.exe"), "image": { "diffusionModel": f("z.gguf") }, "edit": { "diffusionModel": f("qie.gguf"), "vae": f("vae.st"), "llm": f("vl.gguf") } });
        let mut hands = Map::new();
        hands.insert("enabled".into(), json!(true));
        for hd in ["files", "run", "schedules", "apps", "office", "security", "maker", "mcp"] {
            hands.insert(hd.into(), json!({ "on": true }));
        }
        hands.insert("folders".into(), json!([p(&inn)]));
        let cfg = json!({
            "agentDir": p(&agent), "innDir": p(&inn), "dataDir": p(&data), "painterDir": p(&painter), "defaultPainterDir": p(&painter),
            "settingsFile": p(&data.join("settings.json")), "readRoots": [p(&inn)], "readOnlyRoots": [], "recycleBin": false,
            "models": { "bob": "lab-teacher" }, "engine": "llamacpp", "ollamaUrl": "http://127.0.0.1:1",
            "painter": { "engine": "sdcpp", "sdcpp": sdcpp }, "stt": { "provider": "http" }, "hands": hands, "howtos": { "on": true }, "webSearch": true, "projects": {},
        });
        let m = &b.machine;
        let scrub = StandIns::new(&m.home_dir.to_string_lossy(), &m.user_name, &|k| m.env(k).map(str::to_string), &p(&agent));
        let env = Env {
            cfg,
            home: Home { config_file: agent.join("config.json"), agent_dir: agent.clone(), inn_dir: inn.clone(), data_dir: data.clone() },
            os: Os::from_platform(&m.platform),
            home_dir: m.home_dir.to_string_lossy().into_owned(),
            ram_total: 0,
            ram_free: 0,
            can: Can { hearing: true, pictures: true, edits: true, ..Can::default() },
            max_ctx: None,
            meaning_groups: vec![],
            recalled: String::new(),
            // The computer's details, for the Hands' lines; the stand-ins hide its names before anything leaves.
            machine: Some(m.clone()),
        };
        let family = crate::agent::request::family_of(teacher_name);
        let kit = Kit { env, tmp, family, scrub };
        // The first turn is built once here, so a front desk the port can't build stops the job before the teacher starts.
        kit.turn(&[])?;
        Ok(kit)
    }

    /// turn(loaded): the system prompt and the tools, both with stand-ins.
    pub fn turn(&self, loaded: &[String]) -> Result<(String, Vec<Value>), String> {
        let mut g = built(Groups::start(&self.env, "", self.family, &[]))?;
        g.loaded = loaded.to_vec();
        let sys = built(with_limits(&self.env, system_prompt(&self.env, None, words::NOW_IN_NOTE, None, ""), Some(&g), None))?;
        let tools = built(g.front_desk_tools(&self.env))?;
        Ok((self.scrub.text(&sys), tools.iter().map(|t| self.scrub.deep(t)).collect()))
    }

    /// toolbox.js guessGroups: the groups a message's words add.
    pub fn guess_groups(&self, text: &str) -> Vec<String> {
        Groups::start(&self.env, text, self.family, &[]).map(|g| g.loaded).unwrap_or_default()
    }

    /// use_tools: the group added to `loaded`, and what the tool says.
    pub fn use_tools(&self, args: &Value, loaded: &mut Vec<String>) -> Result<String, String> {
        let text = built(use_tools(&self.env, args.get("group"), loaded))?;
        let id = js::trim(&js::string_or_empty(args.get("group").filter(|g| truthy(Some(g)))).to_lowercase()).to_string();
        if text.starts_with(&format!("Added {id}:")) && !loaded.contains(&id) {
            loaded.push(id);
        }
        Ok(self.scrub.text(&text))
    }
}

// ---------------------------------------------------------------- writing the lessons (lab-write.js writeLessons)

/// What writeLessons is given.
pub struct WriteJob<'a> {
    pub port: u16,
    pub out: &'a Path,
    pub skills: &'a [String],
    pub count: usize,
    pub think: &'a str,
    pub ideas_only: bool,
}

fn append_line(f: &Path, line: &str) -> Result<(), String> {
    let mut o = std::fs::OpenOptions::new().create(true).append(true).open(f).map_err(|e| e.to_string())?;
    o.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())
}

/// The first JSON array in a text, its strings (`JSON.parse(s.match(/\[[\s\S]*\]/)[0])`).
pub(crate) fn json_array(s: &str) -> Option<Vec<Value>> {
    let (a, z) = (s.find('[')?, s.rfind(']')?);
    if z < a {
        return None;
    }
    serde_json::from_str::<Vec<Value>>(&s[a..=z]).ok()
}

/// writeLessons: `count` lessons over `skills` into `out`, ideas.jsonl beside it. Gives how many lessons there are.
pub fn write_lessons(j: &WriteJob, kit: &Kit, stop: &Signal, on_progress: &mut dyn FnMut(usize, usize)) -> Result<usize, String> {
    let picked: Vec<&Skill> = SKILLS.iter().filter(|s| j.skills.iter().any(|x| x == s.id)).collect();
    if picked.is_empty() {
        return Err("Pick at least one skill.".into());
    }
    let dir = j.out.parent().map(Path::to_path_buf).unwrap_or_default();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ideas_file = dir.join("ideas.jsonl");
    let mut ideas: Vec<Value> = read_jsonl(&ideas_file);
    let mut seen: Vec<String> = ideas.iter().map(|i| js::string_or_empty(i.get("text")).to_lowercase()).collect();
    // Stage 1: what people say, in batches of 25 per skill, until each skill has its share.
    if !j.ideas_only {
        for s in &picked {
            let want = j.count.div_ceil(picked.len());
            let mut tries = 0usize;
            while ideas.iter().filter(|i| i.get("skill") == Some(&json!(s.id))).count() < want && {
                let go = tries < want.div_ceil(10) + 5;
                tries += 1;
                go
            } {
                if stop.aborted() {
                    return Err(STOPPED.into());
                }
                let style = STYLES[tries % STYLES.len()];
                let ask = format!("Write 25 different messages a person might type to their desktop AI assistant about: {} Make them {style}. Each one different in topic and wording. Use neutral or no names. When a message shares code, an error or a file, write it out in full, never a placeholder like [code snippet]. Reply with only a JSON array of strings.", s.what);
                let Ok(msg) = teacher_chat(j.port, &[json!({ "role": "user", "content": ask })], &[], false, 2500, 1.0, stop) else {
                    if stop.aborted() {
                        return Err(STOPPED.into());
                    }
                    continue;
                };
                for t in json_array(&msg.content).unwrap_or_default() {
                    let t = js::trim(&js::string_or_empty(Some(&t))).to_string();
                    let low = t.to_lowercase();
                    if jsre::test(PLACEHOLDER, "i", &t) || js::len16(&t) < 2 || js::len16(&t) > 800 || seen.contains(&low) {
                        continue;
                    }
                    seen.push(low);
                    let i = json!({ "id": format!("i{}", ideas.len()), "skill": s.id, "text": t });
                    append_line(&ideas_file, &i.to_string())?;
                    ideas.push(i);
                }
            }
        }
    }
    // Stage 2: the lessons, in a mixed order that stays the same between runs.
    let done: Vec<String> = read_jsonl(j.out).iter().map(|l| js::string(l.get("idea"))).collect();
    let mut queue: Vec<&Value> = ideas.iter().filter(|i| picked.iter().any(|s| i.get("skill") == Some(&json!(s.id)))).collect();
    queue.sort_by_cached_key(|i| h(&js::string(i.get("id"))));
    let mut uniq = done.clone();
    uniq.sort();
    uniq.dedup();
    let mut n = uniq.len();
    on_progress(n, j.count);
    for idea in queue {
        if n >= j.count {
            break;
        }
        let id = js::string(idea.get("id"));
        if done.contains(&id) {
            continue;
        }
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let skill = picked.iter().find(|s| idea.get("skill") == Some(&json!(s.id))).unwrap();
        let think = j.think == "on" || (j.think == "half" && even(&id)) || skill.think;
        match one_lesson(j.port, idea, skill, think, kit, stop) {
            Ok(Some(lesson)) => {
                append_line(j.out, &kit.scrub.deep(&lesson).to_string())?;
                n += 1;
                on_progress(n, j.count);
            }
            Ok(None) => {}
            Err(_) if stop.aborted() => return Err(STOPPED.into()),
            Err(_) => {}
        }
    }
    Ok(n)
}

/// oneLesson: one assistant turn, up to five rounds of tool calls, the tool results played by the teacher.
fn one_lesson(port: u16, idea: &Value, skill: &Skill, think: bool, kit: &Kit, stop: &Signal) -> Result<Option<Value>, String> {
    let text = js::string(idea.get("text"));
    let mut loaded = kit.guess_groups(&text);
    let mut saved: Vec<Value> = vec![json!({ "role": "user", "content": text })];
    let mut fail_next = skill.fail_first;
    for round in 0..5 {
        let (sys, tools) = kit.turn(&loaded)?;
        let tools = if skill.no_tools { vec![] } else { tools };
        let sys = if skill.extra.is_empty() { sys } else { format!("{sys}\n\n{}", skill.extra) };
        let mut msgs = vec![json!({ "role": "system", "content": sys })];
        msgs.extend(saved.iter().cloned());
        let msg = teacher_chat(port, &msgs, &tools, think, if think { 6000 } else { 2000 }, 0.7, stop)?;
        let calls: Vec<&Value> = msg.calls.iter().filter(|c| truthy(c.pointer("/function/name"))).collect();
        let content = no_think(&msg.content);
        let thought = js::trim(&msg.reasoning).to_string();
        let with_thought = |mut m: Value| {
            if !thought.is_empty() {
                m["reasoning_content"] = json!(thought);
            }
            m
        };
        if calls.is_empty() {
            if content.is_empty() {
                return Ok(None);
            }
            saved.push(with_thought(json!({ "role": "assistant", "content": content })));
            return Ok(Some(json!({ "idea": idea["id"], "skill": skill.id, "job": skill.id, "think": think, "messages": saved })));
        }
        let shaped: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let id = c.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("call_{round}_{i}"));
                let args = match c.pointer("/function/arguments") {
                    Some(Value::String(s)) => s.clone(),
                    Some(v) if truthy(Some(v)) => crate::saving::compact(v),
                    _ => "{}".into(),
                };
                json!({ "id": id, "type": "function", "function": { "name": c["function"]["name"], "arguments": args } })
            })
            .collect();
        let mut a = json!({ "role": "assistant", "content": content });
        if !thought.is_empty() {
            a["reasoning_content"] = json!(thought);
        }
        a["tool_calls"] = json!(shaped);
        saved.push(a);
        for c in &shaped {
            let name = js::string(c.pointer("/function/name"));
            let raw = js::string(c.pointer("/function/arguments"));
            let args: Value = serde_json::from_str(if raw.is_empty() { "{}" } else { &raw }).unwrap_or(json!({}));
            let result = if name == "use_tools" {
                kit.use_tools(&args, &mut loaded).unwrap_or_else(|e| format!("Error: {e}"))
            } else {
                let fail = std::mem::replace(&mut fail_next, false);
                let shown = js::slice(&crate::saving::compact(&args), 1500);
                let ask = if fail {
                    format!("You are the \"{name}\" tool inside a desktop AI assistant on a Windows PC. It was called with {shown} and it FAILED this time (a realistic failure: wrong path, file missing, syntax error with a traceback, permission denied, timeout). Write only the short error output.")
                } else {
                    format!("You are the \"{name}\" tool inside a desktop AI assistant on a Windows PC. It was called with {shown}. Write the short, realistic plain-text result this tool would return (under 120 words). If it made or changed a file, give a plausible file name. Only the result.")
                };
                let m = teacher_chat(port, &[json!({ "role": "user", "content": ask })], &[], false, 400, 0.7, stop)?;
                no_think(if m.content.is_empty() { "Done." } else { &m.content })
            };
            saved.push(json!({ "role": "tool", "tool_call_id": c["id"], "name": name, "content": js::slice(&result, 4000) }));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------- the job (lab-lesson-jobs.js startWrite, goWrite)

/// The checks startWrite and startBuild make (the Lab on, no job, not Gaming), in Node's order.
pub(crate) fn lesson_checks(b: &Brain, cfg: &Value) -> Result<(), String> {
    if !crate::lab::lab_on(cfg) {
        return Err("The Computer Science Lab is off. Turn it on in Settings, How Bob works, Brains.".into());
    }
    if b.lab.busy() {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    if cfg.get("session") == Some(&json!("light")) {
        return Err("Gaming is on, so the Lab waits. Switch the session to Normal to run it.".into());
    }
    Ok(())
}

/// A teacher's name for the tool sets: `${id} ${name} ${basename(gguf)}`, trimmed.
pub(crate) fn teacher_label(t: &Value) -> String {
    let g = js::string_or_empty(t.get("gguf"));
    let base = if g.is_empty() { String::new() } else { crate::lab_plans::basename(&g) };
    js::trim(&format!("{} {} {}", js::string_or_empty(t.get("id")), js::string_or_empty(t.get("name")), base)).to_string()
}

/// startWrite: the checks, the plan, Bob's own brain off the card (asked first), write.json, then the job.
pub(crate) fn start_write(b: &Brain, w: &Value, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    lesson_checks(b, &cfg)?;
    let p = plan_write(&cfg, &b.machine, w);
    if let Some(e) = p.problems.first() {
        return Err(e.clone());
    }
    if let Some(ask) = card_check(b, unload) {
        return Ok(ask);
    }
    let teacher = p.teacher.clone().unwrap_or(json!({}));
    let tname = js::string_or_empty(teacher.get("name"));
    std::fs::create_dir_all(&p.dir).map_err(|e| e.to_string())?;
    let mut rec = p.write.clone();
    rec["teacherName"] = json!(tname);
    rec["at"] = js::num(crate::lab_play::now());
    rec["done"] = json!(false);
    write_json(&p.dir.join("write.json"), &rec).map_err(|e| e.to_string())?;
    let count = js::number(p.write.get("count"));
    let steps = vec![("teacher".to_string(), format!("Start {tname} as the teacher")), ("write".to_string(), format!("Write {count} lessons"))];
    let mut spec = Spec::new("write", p.name.clone(), teacher.get("id").cloned().unwrap_or(Value::Null), json!(tname), steps);
    spec.stopped = "You stopped it. The lessons written so far are kept; start it again with the same name to carry on.".into();
    let (slug, write) = (p.slug.clone(), p.write.clone());
    let started = run_job(b, &cfg, spec, move |x| go_write(x, p, teacher))?;
    let id = js::string(started.pointer("/started/id"));
    b.lab.update(&cfg, &id, |r| {
        r["slug"] = json!(slug);
        r["write"] = write;
    });
    Ok(started)
}

/// goWrite: the teacher on the Lab's server, the writer, then write.json marked done.
fn go_write(x: &Ctx, p: WritePlan, teacher: Value) -> Result<Value, String> {
    let log_fn = dir_log(p.dir.clone());
    let log: Log = &log_fn;
    let res = write_work(x, &p, &teacher, log);
    if let Err(e) = &res {
        log(&format!("failed: {e}"));
    }
    res
}

fn write_work(x: &Ctx, p: &WritePlan, teacher: &Value, log: Log) -> Result<Value, String> {
    let b = x.b;
    let tname = js::string_or_empty(teacher.get("name"));
    x.set("teacher", "running", None);
    let exe = tool(&x.cfg, &b.machine, "llama-server").path;
    let mut srv = start_server(&exe, &js::string_or_empty(teacher.get("gguf")), Serve { ctx: Some(16384), ..Serve::default() }, &child_env(b), &x.stop, log)?;
    x.set("teacher", "done", None);
    x.set("write", "running", None);
    let t0 = crate::lab_play::now();
    let kit = Kit::new(b, &teacher_label(teacher))?;
    let count = js::number(p.write.get("count")) as usize;
    let skills: Vec<String> = p.write["skills"].as_array().into_iter().flatten().map(|s| js::string(Some(s))).collect();
    let think = js::string(p.write.get("think"));
    let job = WriteJob { port: srv.port, out: &p.out, skills: &skills, count, think: &think, ideas_only: p.write.get("mine") == Some(&json!(true)) };
    let n = write_lessons(&job, &kit, &x.stop, &mut |d, total| {
        x.progress(100.0 * d as f64 / total.max(1) as f64, Some(&format!("Write {total} lessons: {d} written")));
    });
    srv.stop();
    drop(kit);
    let n = n?;
    if n == 0 {
        return Err(format!("{tname} didn't write any lessons Bob could use. A teacher that knows tools and answers in JSON works best."));
    }
    x.set("write", "done", None);
    let mut rec = p.write.clone();
    rec["teacherName"] = json!(tname);
    rec["at"] = js::num(crate::lab_play::now());
    rec["done"] = json!(true);
    rec["written"] = json!(n);
    write_json(&p.dir.join("write.json"), &rec).map_err(|e| e.to_string())?;
    let out = b.machine.path_text(&p.out);
    let notes = if n < count { Some(json!([format!("{tname} gave {n} usable lessons of the {count} asked for. Start it again with the same name to write more.")])) } else { None };
    b.lab.update(&x.cfg, &x.id, |r| {
        r["files"] = json!({ "lessons": out });
        if let Some(nt) = notes {
            r["notes"] = nt;
        }
    });
    Ok(json!({ "lessons": n, "of": count, "skills": skills, "minutes": js::round((crate::lab_play::now() - t0) / 60000.0) }))
}

/// POST /api/lab/write.
pub fn write_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let empty = json!({});
    let w = match form_of(&bd, "write", "name", &empty) {
        Ok(w) => w.clone(),
        Err(e) => return Reply::err(400, &e),
    };
    reply(start_write(b, &w, get(&bd, "unload") == Some(&json!(true))))
}

// ---------------------------------------------------------------- Teach it from my mistakes (lab-mistakes.js)

pub const MISTAKES_NAME: &str = "From my mistakes";
/// Every idea is one skill, so the writer makes none of its own.
pub const MISTAKES_SKILL: &str = "tools";

/// readMyTests: the saved tests' asks (<data>/my-tests.jsonl), each once, none over 800 letters.
pub fn read_my_tests(cfg: &Value) -> Vec<Value> {
    let Ok(raw) = std::fs::read(PathBuf::from(js::string_or_empty(get(cfg, "dataDir"))).join("my-tests.jsonl")) else { return vec![] };
    let text = String::from_utf8_lossy(&raw);
    let mut out: Vec<Value> = vec![];
    let mut seen: Vec<String> = vec![];
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if js::trim(line).is_empty() {
            continue;
        }
        let Ok(o) = serde_json::from_str::<Value>(line) else { continue };
        let t = js::trim(&js::string_or_empty(get(&o, "text"))).to_string();
        let low = t.to_lowercase();
        if t.is_empty() || js::len16(&t) > 800 || seen.contains(&low) {
            continue;
        }
        seen.push(low);
        let raw_id = match get(&o, "id").filter(|v| truthy(Some(v))) {
            Some(v) => js::string(Some(v)),
            None => out.len().to_string(),
        };
        let id: String = raw_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
        let id = js::slice(&id, 40);
        let id = if id.is_empty() { out.len().to_string() } else { id };
        let need: Vec<Value> = get(&o, "need").and_then(Value::as_array).map(|a| a.iter().map(|x| json!(js::string(Some(x)))).collect()).unwrap_or_default();
        out.push(json!({ "id": id, "text": t, "need": need, "why": js::slice(&js::string_or_empty(get(&o, "why")), 300) }));
    }
    out
}

/// seedIdeas: the asks as the writer's ideas, keeping ones already there. Gives how many ideas the set has in all.
pub fn seed_ideas(dir: &Path, cases: &[Value]) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = dir.join("ideas.jsonl");
    let have = read_jsonl(&file);
    let seen: Vec<String> = have.iter().map(|i| js::string_or_empty(i.get("text")).to_lowercase()).collect();
    let add: Vec<String> = cases
        .iter()
        .filter(|c| !seen.contains(&js::string(c.get("text")).to_lowercase()))
        .map(|c| json!({ "id": format!("m-{}", js::string(c.get("id"))), "skill": MISTAKES_SKILL, "text": c["text"] }).to_string())
        .collect();
    if !add.is_empty() {
        let mut o = std::fs::OpenOptions::new().create(true).append(true).open(&file).map_err(|e| e.to_string())?;
        o.write_all(format!("{}\n", add.join("\n")).as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(have.len() + add.len())
}

/// lab-forge-jobs.js startMistakes.
pub(crate) fn start_mistakes(b: &Brain, teacher: &str, unload: bool) -> Result<Value, String> {
    let cfg = b.cfg();
    let cases = read_my_tests(&cfg);
    if cases.is_empty() {
        return Err("There are no saved tests yet. Press Save as a test on a reply that went wrong, then come back.".into());
    }
    let dir = crate::lab::lab_dir(&cfg).join("lessons").join(slug_of(Some(&json!(MISTAKES_NAME))));
    let w = json!({ "name": MISTAKES_NAME, "teacher": teacher, "skills": [MISTAKES_SKILL], "think": "half", "mine": true });
    let mut first = w.clone();
    first["count"] = json!(cases.len());
    let pl = plan_write(&cfg, &b.machine, &first);
    if let Some(e) = pl.problems.first() {
        return Err(e.clone());
    }
    let count = seed_ideas(&dir, &cases)?;
    let mut w = w;
    w["count"] = json!(count);
    start_write(b, &w, unload)
}

/// POST /api/lab/mistakes.
pub fn mistakes_route(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let teacher = match get(&bd, "teacher").filter(|t| truthy(Some(t))) {
        Some(t) => js::string(Some(t)),
        None => String::new(),
    };
    reply(start_mistakes(b, &teacher, get(&bd, "unload") == Some(&json!(true))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stand_ins_as_node() {
        let env = |k: &str| match k {
            "USERNAME" => Some("Sam".to_string()),
            "HOME" => Some("/home/sam".to_string()),
            _ => None,
        };
        let s = StandIns::new("C:\\Users\\Sam", "root", &env, "C:\\Users\\Sam\\AppData\\Local\\Temp\\x\\Agent");
        assert_eq!(s.text("C:\\Users\\Sam\\AppData\\Local\\Temp\\x\\Agent\\inn"), "C:\\Users\\you\\Bob\\inn");
        assert_eq!(s.text("C:/Users/Sam/Documents and /home/sam/x"), "C:/Users/you/Documents and C:/Users/you/x");
        assert_eq!(s.text("Ask Sam, not Samuel or sam."), "Ask you, not Samuel or you.");
        assert_eq!(s.deep(&json!({ "Sam": ["C:\\Users\\Sam"] })), json!({ "Sam": ["C:\\Users\\you"] }));
    }

    #[test]
    fn json_arrays_and_placeholders() {
        assert_eq!(json_array("Sure:\n[\"a\", \"b\"] done"), Some(vec![json!("a"), json!("b")]));
        assert_eq!(json_array("no list"), None);
        assert!(jsre::test(PLACEHOLDER, "i", "fix this [Code Snippet]"));
        assert!(jsre::test(PLACEHOLDER, "i", "<paste here>"));
        assert!(!jsre::test(PLACEHOLDER, "i", "fix arr[i] please"));
    }

    #[test]
    fn my_tests_read_as_node() {
        let d = std::env::temp_dir().join(format!("ls-mytests-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("my-tests.jsonl"), "{\"id\":\"a b!\",\"text\":\" Open my notes \",\"need\":[\"read\",2]}\r\n\nnot json\n{\"text\":\"open my NOTES\"}\n{\"text\":\"Two\",\"why\":\"x\"}\n").unwrap();
        let cfg = json!({ "dataDir": d.to_string_lossy() });
        let t = read_my_tests(&cfg);
        assert_eq!(t, vec![json!({ "id": "ab", "text": "Open my notes", "need": ["read", "2"], "why": "" }), json!({ "id": "1", "text": "Two", "need": [], "why": "x" })]);
        let set = d.join("set");
        assert_eq!(seed_ideas(&set, &t).unwrap(), 2);
        assert_eq!(seed_ideas(&set, &t).unwrap(), 2);
        assert_eq!(read_jsonl(&set.join("ideas.jsonl"))[0], json!({ "id": "m-ab", "skill": "tools", "text": "Open my notes" }));
        let _ = std::fs::remove_dir_all(&d);
    }
}
