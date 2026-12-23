//! Teach with parents (src/lab_council.rs), whole runs over the real routes. The child, the parents and the services
//! are stand-ins in this file: nothing here reaches a real one or spends anything, and the keys are made up.

use lightsmith_brain::agent::live::{Desk, FixedLink, Setup};
use lightsmith_brain::agent::stream::Wait;
use lightsmith_brain::agent::{Can, Env, Os};
use lightsmith_brain::outside::{Cut, Fetch, Opened};
use lightsmith_brain::{config, Brain, Call, Home, Machine};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const KEY: &str = "made-up-key-000111";
const CHILD: &str = "http://127.0.0.1:9/v1";

#[derive(Default)]
struct World {
    child: AtomicUsize,
    /// (address, authorization, body) of every parent request.
    parents: Mutex<Vec<(String, String, Value)>>,
    flag: AtomicBool,
    /// The child stops answering after this many answers (0: never).
    child_ends: AtomicUsize,
    /// Every answer waits this long.
    slow: AtomicBool,
}

impl World {
    /// The child's three answers to a job: one that fails its check, then two that pass.
    fn child(&self, body: &Value) -> Value {
        let n = self.child.fetch_add(1, Ordering::SeqCst) % 3;
        let call = |name: &str, args: Value| json!({ "tool_calls": [{ "index": 0, "id": "c", "function": { "name": name, "arguments": args.to_string() } }] });
        let ask = body["messages"].as_array().unwrap().iter().find(|m| m["role"] == "user").unwrap()["content"].as_str().unwrap().to_string();
        let opened = body["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap().lines().find(|l| l.starts_with("http")).unwrap().to_string());
        let known = ask.contains("capital") || ask.contains("boil");
        match (n, opened) {
            (0, _) if known => call("web_search", json!({ "query": "x" })),
            (0, _) => json!({ "content": "From memory." }),
            (_, Some(url)) => call("fetch_page", json!({ "url": url })),
            (_, None) if known => json!({ "content": format!("Paris. 100. ({n})") }),
            _ => call("web_search", json!({ "query": format!("words {n}") })),
        }
    }
}

impl Fetch for World {
    fn open(&self, _m: &str, _u: &str, _h: &[(String, String)], _c: &Arc<Cut>) -> Result<Opened, String> {
        Err("never asked this way".into())
    }
    fn send_web(&self, _m: &str, url: &str, headers: &[(String, String)], body: &[u8], _c: &Arc<Cut>) -> Result<Opened, String> {
        if self.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let body: Value = serde_json::from_slice(body).unwrap();
        let ends = self.child_ends.load(Ordering::SeqCst);
        let delta = if url.starts_with(CHILD) {
            if ends > 0 && self.child.load(Ordering::SeqCst) >= ends {
                return Err("connection refused".into());
            }
            assert_eq!((&body["temperature"], &body["max_tokens"]), (&json!(1), &json!(4096)));
            self.child(&body)
        } else {
            let auth = headers.iter().find(|h| h.0 == "Authorization").map(|h| h.1.clone()).unwrap_or_default();
            self.parents.lock().unwrap().push((url.into(), auth, body.clone()));
            let ask = body["messages"][1]["content"].as_str().unwrap();
            json!({ "content": if !ask.contains("Flag an answer only") {
                "<think>hm</think>{\"ranking\":[\"A\",\"B\"],\"scores\":{\"A\":9,\"B\":4}}"
            } else if self.flag.load(Ordering::SeqCst) {
                "{\"flagged\":[\"A\"],\"why\":{\"A\":\"made up a version\"}}"
            } else {
                "{\"flagged\":[]}"
            } })
        };
        let lines = [json!({ "choices": [{ "delta": delta }] }), json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }), json!({ "choices": [], "usage": { "prompt_tokens": 4000, "completion_tokens": 1000, "cost": 0.05 } })];
        let text = lines.iter().map(|l| format!("data: {l}\n\n")).collect::<String>() + "data: [DONE]\n\n";
        Ok(Opened { status: 200, headers: vec![], body: Box::new(std::io::Cursor::new(text.into_bytes())) })
    }
}

struct Rig {
    root: PathBuf,
    brain: Brain,
    world: Arc<World>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn rig(tag: &str) -> Rig {
    let root = std::env::temp_dir().join(format!("ls-council-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home_dir = root.join("home");
    std::fs::create_dir_all(home_dir.join("inn/bob")).unwrap();
    let cfg = json!({
        "engine": "llamacpp",
        "rentals": { "enabled": { "openrouter": true }, "caps": { "month": 1, "job": 0.5, "minutes": 0 }, "list": [{ "id": "rental01", "name": "Big one", "service": "openrouter", "model": "zai/glm-5.3" }], "current": "" },
    });
    let file = root.join("config.json");
    std::fs::write(&file, cfg.to_string()).unwrap();
    let home = Home::new(file, Some(home_dir.clone()), &cfg);
    let mut machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    for k in ["OPENROUTER_API_KEY", "MINIMAX_API_KEY"] {
        machine.env.insert(k.into(), KEY.into());
    }
    let (h, m, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h, &m), home: h.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m.clone()) })),
        link: Arc::new(FixedLink { port: 1, wait: Wait::default() }),
        now: Box::new(|| 1_700_000_000_000),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let world = Arc::new(World::default());
    desk.set_web(world.clone(), Arc::default());
    desk.set_rent_keys(Arc::new(|_: &str| KEY.to_string()));
    let brain = Brain::with_machine(home, machine);
    let _ = brain.agent.set(desk);
    Rig { root, brain, world }
}

impl Rig {
    fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let on: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
        let c = if method == "GET" { Call::get(path) } else { Call::post(path, body) };
        let r = (lightsmith_brain::find(&on, method, path).unwrap().handle)(&self.brain, &c);
        (r.status, r.body)
    }
    /// Starts a run and waits for its end.
    fn run(&self, plan: Value) -> Value {
        let id = self.start(plan);
        self.end(&id)
    }
    fn start(&self, plan: Value) -> String {
        let (s, v) = self.ask("POST", "/api/lab/council/start", json!({ "plan": plan }));
        assert_eq!(s, 200, "{v}");
        v["started"]["id"].as_str().unwrap().to_string()
    }
    fn end(&self, id: &str) -> Value {
        let end = Instant::now() + Duration::from_secs(30);
        while Instant::now() < end {
            let r = self.brain.lab.update(&self.brain.cfg(), id, |_| {});
            if r["state"] != "running" && !self.brain.lab.busy() {
                return r;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the run never ended");
    }
}

fn lines(dir: &str, f: &str) -> Vec<Value> {
    std::fs::read_to_string(Path::new(dir).join(f)).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn plan() -> Value {
    json!({ "child": { "who": "address", "url": CHILD }, "groups": ["lookup"], "answers": 3, "cap": 2, "parents": [{ "who": "minimax", "jobs": ["lookup"] }] })
}

#[test]
fn a_whole_run_makes_pairs_the_forge_can_pick() {
    let r = rig("run");
    let (_, v) = r.ask("GET", "/api/lab/council", Value::Null);
    let ids: Vec<&str> = v["agents"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["own", "minimax", "rental:rental01"]);
    assert_eq!((&v["allowed"], &v["groups"][1]["jobs"]), (&json!(false), &json!(8)));

    // Paying needs its switch.
    let (_, c) = r.ask("POST", "/api/lab/council/check", json!({ "plan": plan() }));
    assert!(c["ok"] == false && c["problems"][0].as_str().unwrap().contains("Let the Lab pay"), "{c}");
    assert_eq!(r.ask("POST", "/api/lab/council/start", json!({ "plan": plan() })).0, 400);
    assert!(r.world.parents.lock().unwrap().is_empty(), "nothing is asked before Start");
    r.ask("POST", "/api/lab/council/allow", json!({ "on": true }));
    let (_, c) = r.ask("POST", "/api/lab/council/check", json!({ "plan": plan() }));
    assert!(c["ok"] == true && c["cost"].as_f64().unwrap() > 0.0 && c["notes"].to_string().contains("improve its own service"), "{c}");

    let run = r.run(plan());
    let rep = &run["report"];
    assert_eq!((&run["state"], &rep["done"], &rep["ended"]), (&json!("done"), &json!(8), &json!("")), "{run}");
    assert_eq!((&rep["pairs"], &rep["marked"]), (&json!(16), &json!(16)), "a pair by the checks and one by the parent, for each job");
    // Eight replies of 4000 tokens read and 1000 written.
    assert!((rep["cost"].as_f64().unwrap() - 8.0 * (4000.0 * 0.8 + 1000.0 * 3.1) / 1e6).abs() < 1e-4, "{rep}");
    let asked = r.world.parents.lock().unwrap().clone();
    assert_eq!(asked.len(), 8);
    assert!(asked.iter().all(|(u, a, b)| u == "https://api.minimax.io/v1/chat/completions" && a == &format!("Bearer {KEY}") && b["reasoning_effort"] == "low" && b["model"] == "MiniMax-M4"));

    let dir = rep["folder"].as_str().unwrap();
    let (pairs, sets) = (lines(dir, "pairs.jsonl"), serde_json::from_str::<Value>(&std::fs::read_to_string(Path::new(dir).join("toolsets.json")).unwrap()).unwrap());
    for p in &pairs {
        assert!(p["prompt"].as_array().unwrap().iter().all(|m| m["role"] != "system"), "the system line lives in toolsets.json");
        for k in ["chosen", "rejected"] {
            assert_eq!(p[k][0]["role"], "assistant");
            assert!(sets[p[k][0]["set"].as_str().unwrap()]["system"].is_string());
        }
    }
    let rewards = lines(dir, "rewards.jsonl");
    assert!(rewards.iter().all(|x| (x["check"] == "fail") == (x["reward"] == 0.0)) && rewards.iter().any(|x| x["score"] == 9.0));
    for f in std::fs::read_dir(dir).unwrap().flatten() {
        assert!(!std::fs::read_to_string(f.path()).unwrap().contains(KEY), "the key is never written");
    }
    // The Forge lists it with its other preference sets.
    assert_eq!(lightsmith_brain::forge::protocol_pairs(&r.brain.cfg()).iter().map(|p| (p.pairs, p.marked)).collect::<Vec<_>>(), [(16.0, 16.0)]);
}

#[test]
fn a_rented_parent_raises_its_limits_and_the_runs_own_limit_stops_it() {
    let r = rig("cap");
    r.ask("POST", "/api/lab/council/allow", json!({ "on": true }));
    let mut p = plan();
    p["parents"] = json!([{ "who": "rental:rental01", "name": "Big one", "jobs": ["lookup"] }]);
    let (_, c) = r.ask("POST", "/api/lab/council/check", json!({ "plan": p }));
    assert!(c["notes"].to_string().contains("Start also sets this month's limit to $2.00, the limit for one job to $2.00"), "{c}");
    assert_eq!(r.brain.cfg()["rentals"]["caps"]["month"], 1, "a check changes nothing");
    p["cap"] = json!(0.12);
    let run = r.run(p);
    let rep = &run["report"];
    assert_eq!(rep["ended"], "It reached the $0.12 limit.", "{run}");
    assert_eq!((&rep["done"], &rep["cost"]), (&json!(3), &json!(0.15)), "three replies at 5 cents, then no more");
    assert_eq!(r.brain.cfg()["rentals"]["caps"]["month"], 1, "a limit is never lowered");
    let ledger: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(Path::new(r.brain.cfg()["dataDir"].as_str().unwrap()).join("rentals-ledger.json")).unwrap()).unwrap();
    assert_eq!(ledger.len(), 3, "each reply is on the spending list");
}

#[test]
fn a_flag_fails_an_answer_and_a_free_run_needs_no_switch() {
    let r = rig("flag");
    r.world.flag.store(true, Ordering::SeqCst);
    let mut p = plan();
    p["cap"] = json!(0);
    p["parents"] = json!([{ "who": "address", "url": "http://127.0.0.1:10/v1", "name": "Judge", "jobs": ["lookup"] }, { "who": "address", "url": "http://127.0.0.1:11/v1", "name": "Facts", "role": "check" }]);
    let run = r.run(p);
    assert_eq!((&run["state"], &run["report"]["cost"]), (&json!("done"), &json!(0.0)), "{run}");
    let rewards = lines(run["report"]["folder"].as_str().unwrap(), "rewards.jsonl");
    assert_eq!(rewards.iter().filter(|x| x["why"] == "Facts flagged it: made up a version").count(), 8);
    assert!(r.world.parents.lock().unwrap().iter().all(|(_, a, _)| a.is_empty()), "an address is sent no key");
}

#[test]
fn a_run_that_ends_early_keeps_what_it_graded() {
    let r = rig("early");
    r.ask("POST", "/api/lab/council/allow", json!({ "on": true }));
    r.world.child_ends.store(7, Ordering::SeqCst);
    let run = r.run(plan());
    assert!(run["report"]["ended"].as_str().unwrap().starts_with("The child stopped answering"), "{run}");
    assert_eq!(run["report"]["done"], 2);

    // A child that never answers is a failed run with nothing kept.
    r.world.child_ends.store(1, Ordering::SeqCst);
    let run = r.run(plan());
    assert!(run["state"] == "failed" && run["error"].as_str().unwrap().contains("The child didn't answer"), "{run}");

    // Stop: the jobs graded so far stay.
    r.world.child_ends.store(0, Ordering::SeqCst);
    r.world.slow.store(true, Ordering::SeqCst);
    let id = r.start(plan());
    let end = Instant::now() + Duration::from_secs(20);
    let kept = || lightsmith_brain::forge::protocol_pairs(&r.brain.cfg()).len();
    let before = kept();
    while kept() == before && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    r.brain.lab.job().unwrap().stop.abort();
    let run = r.end(&id);
    assert!(run["state"] == "stopped" && run["error"].as_str().unwrap().contains("are kept"), "{run}");
    assert!(run["report"]["pairs"].as_u64() > Some(0), "{run}");
}
