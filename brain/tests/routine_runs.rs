// Running routines (routine_run.rs, group "routines-run"): Run now and Test through the route, every kind of box, the
// failed pin, pausing after two failed runs, carrying on a cut-off run, the queue, Stop, the once-a-minute look at
// what starts each routine (a time and a folder), the small brain's question against a fake model server on this
// computer, and the background loops ending when the brain stops. Nothing here reaches the internet or the real
// computer: the home is a temp folder, the model server is local and every program is a fake.

use lightsmith_brain::loops::Halt;
use lightsmith_brain::routine_run::{RunDeps, Runner, Started};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

struct Home_ {
    root: PathBuf,
    brain: Brain,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        // Every loop and run this test started ends here, even when it failed.
        self.brain.stop();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str, settings: Value) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-routine-runs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::create_dir_all(root.join("drop")).unwrap();
    std::fs::write(root.join("config.json"), serde_json::to_string(&json!({ "routinesOut": root.join("out") })).unwrap()).unwrap();
    let mut s = json!({ "hands": { "enabled": true, "routines": { "on": true } } });
    for (k, v) in settings.as_object().unwrap() {
        s[k] = v.clone();
    }
    std::fs::write(root.join("home/inn/bob/settings.json"), s.to_string()).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    Home_ { brain: Brain::with_machine(h, Machine::test()), root }
}

fn route(b: &Brain, method: &str, call: Call) -> Reply {
    let r = find(&["routines".to_string(), "routines-run".to_string()], method, "/api/routines").expect("/api/routines");
    (r.handle)(b, &call)
}

fn post(b: &Brain, body: Value) -> Reply {
    route(b, "POST", Call::post("/api/routines", body))
}

fn get(b: &Brain, path: &str) -> Reply {
    route(b, "GET", Call::get(path))
}

/// A routine saved and OK'd: its id.
fn routine(b: &Brain, name: &str, nodes: Value, wires: Value) -> String {
    let id = post(b, json!({ "create": name })).body["routine"]["id"].as_str().unwrap().to_string();
    let r = post(b, json!({ "save": { "bobRoutine": 1, "id": id, "name": name, "nodes": nodes, "wires": wires } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["routine"]["problems"], json!([]), "{}", r.body);
    let hash = r.body["routine"]["hash"].clone();
    let r = post(b, json!({ "approve": id, "hash": hash }));
    assert_eq!(r.body["routine"]["approved"], true, "{}", r.body);
    id
}

fn wire(from: &str, out: &str, to: &str) -> Value {
    json!({ "from": from, "out": out, "to": to })
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_default().replace("\r\n", "\n")
}

/// How long a wait may take before the test fails: only a bound for a run that never comes, never a pace, so a
/// busy computer (every test of the workspace at once) still passes.
const PATIENCE: Duration = Duration::from_secs(120);

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < PATIENCE, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The run's file once it has ended.
fn ended_run(h: &Home_, id: &str, run: &str) -> Value {
    let mut out = Value::Null;
    wait_for("the run to end", || {
        out = get(&h.brain, &format!("/api/routines?id={id}&run={run}")).body;
        out.get("endedAt").is_some() && !h.brain.routines().running(id)
    });
    out
}

/// Run now through the route: the start, words, a file, a tap and a post in the Routines chat, step by step on disk,
/// with Node's logbook lines and the routine's last run.
#[test]
fn run_now_does_every_output() {
    let h = home("now", json!({}));
    let nodes = json!([
        { "id": "n1", "kind": "trigger.manual", "f": {} },
        { "id": "n2", "kind": "text", "f": { "text": "Hello at {{n1.at}}" } },
        { "id": "n3", "kind": "out.file", "f": { "name": "log 1.txt", "text": "{{n2.text}}", "add": true } },
        { "id": "n4", "kind": "out.tap", "f": { "text": "saved {{n3.path}}" } },
        { "id": "n5", "kind": "out.chat", "f": { "text": "Done." } }
    ]);
    let wires = json!([wire("n1", "then", "n2"), wire("n2", "then", "n3"), wire("n3", "then", "n4"), wire("n4", "then", "n5")]);
    let id = routine(&h.brain, "Morning: notes", nodes, wires);
    let r = post(&h.brain, json!({ "runNow": id }));
    assert_eq!(r.status, 200, "{}", r.body);
    let run_id = r.body["run"]["id"].as_str().unwrap_or_else(|| panic!("the run goes on in the background: {}", r.body)).to_string();
    assert!(r.body.get("list").is_some(), "the whole view comes with it");
    let run = ended_run(&h, &id, &run_id);
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(run["dry"], false);
    let labels: Vec<Value> = run["steps"].as_array().unwrap().iter().map(|s| s["label"].clone()).collect();
    assert_eq!(labels.len(), 5, "{run}");
    assert!(run["steps"].as_array().unwrap().iter().all(|s| s["ok"] == true));
    assert!(run.get("at").is_none() && run["begun"] == json!({}));
    // The file name was made safe; "add" puts a new line between runs.
    let file = h.root.join("out/Morning notes/log 1.txt");
    let first = read(file.clone());
    assert!(first.starts_with("Hello at "), "{first}");
    let r = post(&h.brain, json!({ "runNow": id }));
    ended_run(&h, &id, r.body["run"]["id"].as_str().unwrap());
    assert_eq!(read(file).matches('\n').count(), 1);
    // The post goes to the Routines chat, and, as in Node, straight on to its older part: saving a chat never keeps
    // messages ahead of the first question, and nobody asks anything in the Routines chat.
    assert_eq!(read(h.root.join("home/inn/bob/sessions/routines.json")), "[]");
    let older = read(h.root.join("home/inn/bob/sessions/routines.older.json"));
    assert!(older.contains("**Morning: notes** (routine): Done."), "{older}");
    let book = read(h.root.join("home/inn/logbook.md"));
    for line in [format!("| routines | run now: {id} (your click)"), "| routines | \"Morning: notes\" ran".into(), "| routines | tapped you on the shoulder: Morning: notes: saved ".into()] {
        assert!(book.contains(&line), "{line}\n{book}");
    }
    let v = get(&h.brain, &format!("/api/routines?id={id}")).body;
    assert_eq!((v["routine"]["lastRun"]["status"].clone(), v["routine"]["fails"].clone(), v["running"].clone()), (json!("done"), json!(0), json!("")));
    assert_eq!(v["runs"].as_array().unwrap().len(), 2);
}

/// Test only says what each change would do, gives the start made-up values, and leaves the routine's state alone.
#[test]
fn a_test_run_changes_nothing() {
    let h = home("test", json!({}));
    let drop = h.root.join("drop").to_string_lossy().into_owned();
    let nodes = json!([
        { "id": "n1", "kind": "trigger.file", "f": { "folder": drop, "pattern": "*.txt" } },
        { "id": "n2", "kind": "out.file", "f": { "name": "{{n1.name}}", "text": "x" } },
        { "id": "n3", "kind": "tool", "f": { "tool": "notice_board", "action": "add", "content": "c" } },
        { "id": "n4", "kind": "out.tap", "f": { "text": "{{n1.path}}" } }
    ]);
    let id = routine(&h.brain, "T", nodes, json!([wire("n1", "then", "n2"), wire("n2", "then", "n3"), wire("n3", "then", "n4")]));
    let r = post(&h.brain, json!({ "test": id }));
    assert_eq!(r.status, 200, "{}", r.body);
    let run = ended_run(&h, &id, r.body["run"]["id"].as_str().unwrap());
    assert_eq!((run["status"].clone(), run["dry"].clone()), (json!("done"), json!(true)), "{run}");
    let said: Vec<String> = run["steps"].as_array().unwrap().iter().filter_map(|s| s["said"].as_str().map(String::from)).collect();
    assert_eq!(said[0], "Test run: would save example.txt (1 characters)");
    assert!(said[1].starts_with("Test run: would use Notice board with {\"action\":\"add\",\"content\":\"c\"}"), "{said:?}");
    assert!(said[2].starts_with("Test run: would tap you on the shoulder: "), "{said:?}");
    assert!(!h.root.join("out").exists());
    assert_eq!(get(&h.brain, &format!("/api/routines?id={id}")).body["routine"]["lastRun"], Value::Null);
    // Run now needs the Hand and the OK; Test only needs no problems.
    std::fs::write(h.root.join("home/inn/bob/settings.json"), r#"{ "hands": { "enabled": false } }"#).unwrap();
    assert_eq!(post(&h.brain, json!({ "runNow": id })).body, json!({ "error": "The Routines Hand is off (Settings, Hands)." }));
    assert_eq!(post(&h.brain, json!({ "test": id })).status, 200);
}

/// Steps a test drives: tools answer from a script, the brain from another, the clock is the test's and waits are
/// instant (a Wait box waits on the run's own stop, so Stop can be tried).
#[derive(Default)]
struct Fake {
    tools: Mutex<Vec<(String, bool)>>,
    calls: Mutex<Vec<(String, Value)>>,
    brain: Mutex<Vec<Result<String, String>>>,
    asked: Mutex<Vec<String>>,
    outs: Mutex<Vec<String>>,
    /// Told each time something goes out, so a test waits for that and not for a set time.
    out_said: Condvar,
    clock: AtomicI64,
    real_waits: AtomicBool,
}

impl RunDeps for Fake {
    fn call_tool(&self, name: &str, args: &Value) -> (String, bool) {
        self.calls.lock().unwrap().push((name.to_string(), args.clone()));
        let mut t = self.tools.lock().unwrap();
        if t.is_empty() {
            ("ok".into(), true)
        } else {
            t.remove(0)
        }
    }
    fn ask_brain(&self, q: &str, input: &str, _yes_no: bool, _halt: &Halt) -> Result<String, String> {
        self.asked.lock().unwrap().push(format!("{q} | {input}"));
        let mut b = self.brain.lock().unwrap();
        if b.is_empty() {
            Ok("yes".into())
        } else {
            b.remove(0)
        }
    }
    fn write_out(&self, name: &str, text: &str, _add: bool) -> Result<String, String> {
        self.outs.lock().unwrap().push(format!("{name}={text}"));
        self.out_said.notify_all();
        Ok(format!("/out/{name}"))
    }
    fn made(&self, _p: &str) -> Result<(), String> {
        Ok(())
    }
    fn notice(&self, _t: &str) -> Result<(), String> {
        Ok(())
    }
    fn tap(&self, t: &str) -> Result<(), String> {
        self.outs.lock().unwrap().push(format!("tap={t}"));
        self.out_said.notify_all();
        Ok(())
    }
    fn chat(&self, _t: &str) -> Result<(), String> {
        Ok(())
    }
    fn save_run(&self, _run: &Value) {}
    fn now(&self) -> f64 {
        self.clock.fetch_add(1, Ordering::SeqCst) as f64
    }
    fn sleep(&self, ms: u64, halt: &Halt) {
        if self.real_waits.load(Ordering::SeqCst) {
            halt.sleep(Duration::from_millis(ms));
        }
    }
    fn tool_limit_ms(&self) -> Option<u64> {
        Some(60_000)
    }
}

impl Fake {
    /// What went out, once there are `n` of them: woken by each one as it goes out.
    fn wait_outs(&self, n: usize) -> Vec<String> {
        let (outs, waited) = self.out_said.wait_timeout_while(self.outs.lock().unwrap(), PATIENCE, |o| o.len() < n).unwrap();
        assert!(!waited.timed_out(), "waited too long for {n} things to go out; there are {:?}", *outs);
        outs.clone()
    }
}

/// The runner with the fake steps in place of the real ones.
fn faked(h: &Home_, fake: Arc<Fake>) -> Arc<Runner> {
    let f = fake.clone();
    let runner = Arc::new(Runner::new(&h.brain, Box::new(move |_r, _v| f.clone() as Arc<dyn RunDeps>)));
    assert!(h.brain.routines.set(runner.clone()).is_ok());
    runner
}

fn view(h: &Home_, id: &str) -> Value {
    get(&h.brain, &format!("/api/routines?id={id}")).body["routine"].clone()
}

fn routine_of(h: &Home_, id: &str) -> Value {
    serde_json::from_str(&read(h.root.join(format!("home/inn/bob/routines/{id}.json")))).unwrap()
}

/// A tool that fails twice (it only looks, so it gets a second try) takes the failed pin; If, Lines, For each and the
/// brain's yes or no carry values along the wires.
#[test]
fn values_flow_and_the_failed_pin_catches_a_failure() {
    let h = home("flow", json!({}));
    let fake = Arc::new(Fake::default());
    *fake.tools.lock().unwrap() = vec![("Error: no such file".into(), false), ("Error: still none".into(), false)];
    *fake.brain.lock().unwrap() = vec![Ok("  Yes, it's urgent.  ".into())];
    let runner = faked(&h, fake.clone());
    let nodes = json!([
        { "id": "n1", "kind": "trigger.manual", "f": {} },
        { "id": "n2", "kind": "tool", "f": { "tool": "read_file", "path": "/x.txt" } },
        { "id": "n3", "kind": "lines", "f": { "text": "a\n b \n\nc" } },
        { "id": "n4", "kind": "forEach", "f": { "list": "{{n3.list}}" } },
        { "id": "n5", "kind": "out.file", "f": { "name": "f{{n4.index}}.txt", "text": "{{n4.item}}" } },
        { "id": "n6", "kind": "brain", "f": { "question": "Urgent?", "input": "{{n2.result}}", "answer": "yesno" } },
        { "id": "n7", "kind": "if", "f": { "test": "yes", "value": "{{n6.yes}}" } },
        { "id": "n8", "kind": "out.tap", "f": { "text": "urgent: {{n6.answer}}" } }
    ]);
    let wires = json!([wire("n1", "then", "n2"), wire("n2", "failed", "n3"), wire("n3", "then", "n4"), wire("n4", "each", "n5"), wire("n4", "done", "n6"), wire("n6", "then", "n7"), wire("n7", "yes", "n8")]);
    let id = routine(&h.brain, "Flow", nodes, wires);
    let r = routine_of(&h, &id);
    let run = runner.go(&r, &Map::new(), false, None).unwrap();
    assert_eq!(run["status"], "done", "{run}");
    let steps = run["steps"].as_array().unwrap();
    assert_eq!((steps[1]["ok"].clone(), steps[1]["pin"].clone(), steps[1]["tries"].clone(), steps[1]["error"].clone()), (json!(false), json!("failed"), json!(2), json!("still none")));
    assert_eq!(*fake.outs.lock().unwrap(), vec!["f0.txt=a", "f1.txt=b", "f2.txt=c", "tap=urgent: Yes, it's urgent."]);
    // The brain got the failed tool's words through the wire.
    assert_eq!(*fake.asked.lock().unwrap(), vec!["Urgent? | Error: still none"]);
    let keys: Vec<Value> = steps.iter().map(|s| s["key"].clone()).collect();
    assert_eq!(keys, vec![json!("n1"), json!("n2"), json!("n3"), json!("n4#0/n5"), json!("n4#1/n5"), json!("n4#2/n5"), json!("n4"), json!("n6"), json!("n7"), json!("n8")]);
    assert_eq!(steps[6]["out"], json!({ "count": 3 }));
}

/// Without a failed pin the run fails at that step; two failed runs in a row pause the routine and tap you, and a Stop
/// box ends a run as done or failed.
#[test]
fn two_failed_runs_pause_the_routine() {
    let h = home("pause", json!({}));
    let fake = Arc::new(Fake::default());
    *fake.tools.lock().unwrap() = vec![("Error: refused".into(), false), ("Error: refused again".into(), false)];
    let runner = faked(&h, fake.clone());
    let nodes = json!([{ "id": "n1", "kind": "trigger.manual", "f": {} }, { "id": "n2", "kind": "tool", "f": { "tool": "write_file", "path": "/x.txt", "content": "y" } }]);
    let id = routine(&h.brain, "Writer", nodes, json!([wire("n1", "then", "n2")]));
    let r = routine_of(&h, &id);
    let run = runner.go(&r, &Map::new(), false, None).unwrap();
    assert_eq!((run["status"].clone(), run["error"].clone(), run["failedAt"].clone()), (json!("failed"), json!("refused"), json!("n2")));
    // A change is tried once.
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    assert_eq!((view(&h, &id)["fails"].clone(), view(&h, &id)["on"].clone()), (json!(1), json!(true)));
    runner.go(&r, &Map::new(), false, None).unwrap();
    let v = view(&h, &id);
    assert_eq!((v["fails"].clone(), v["on"].clone(), v["paused"].clone()), (json!(2), json!(false), json!("Paused after 2 failed runs in a row. Last: refused again")));
    let book = read(h.root.join("home/inn/logbook.md"));
    assert!(book.contains("tapped you on the shoulder: Routine \"Writer\" didn't finish: refused"), "{book}");
    assert!(book.contains("tapped you on the shoulder: Routine \"Writer\" is paused: it failed 2 times in a row. Last time: refused again"), "{book}");
    // A Stop box: failed with its words, or done.
    let nodes = json!([{ "id": "n1", "kind": "trigger.manual", "f": {} }, { "id": "n2", "kind": "stop", "f": { "failed": "true", "why": "Nothing new" } }]);
    let id2 = routine(&h.brain, "Stopper", nodes, json!([wire("n1", "then", "n2")]));
    let run = runner.go(&routine_of(&h, &id2), &Map::new(), false, None).unwrap();
    assert_eq!((run["status"].clone(), run["error"].clone(), run["steps"][1]["said"].clone()), (json!("failed"), json!("Nothing new"), json!("Nothing new")));
}

/// A run cut off by Bob closing carries on from its last finished step; a change that had begun isn't run again; a
/// run of a routine that changed since is stopped instead.
#[test]
fn cut_off_runs_carry_on() {
    let h = home("carry", json!({}));
    let fake = Arc::new(Fake::default());
    let runner = faked(&h, fake.clone());
    let nodes = json!([
        { "id": "n1", "kind": "trigger.manual", "f": {} },
        { "id": "n2", "kind": "text", "f": { "text": "made" } },
        { "id": "n3", "kind": "tool", "f": { "tool": "read_file", "path": "{{n2.text}}" } },
        { "id": "n4", "kind": "out.tap", "f": { "text": "{{n3.text}}" } }
    ]);
    let id = routine(&h.brain, "Carry", nodes, json!([wire("n1", "then", "n2"), wire("n2", "then", "n3"), wire("n3", "then", "n4")]));
    let hash = view(&h, &id)["hash"].clone();
    let runs = h.root.join(format!("home/inn/bob/routines/runs/{id}"));
    std::fs::create_dir_all(&runs).unwrap();
    // n1 and n2 finished, the look-only n3 had begun: it runs again, and n2 is not run again.
    let cut = json!({ "id": "aaaaaaaa-1111", "routine": id, "name": "Carry", "hash": hash, "dry": false, "startedAt": 100, "trigger": { "at": "then" }, "status": "running", "steps": [], "done": { "n1": { "out": { "at": "then" }, "pin": "then" }, "n2": { "out": { "text": "kept" }, "pin": "then" } }, "resumed": 0, "begun": { "n3": 5 } });
    std::fs::write(runs.join("100-aaaaaaaa.json"), cut.to_string()).unwrap();
    // A change (tap) had begun in another run: it is not run again.
    let cut2 = json!({ "id": "bbbbbbbb-2222", "routine": id, "name": "Carry", "hash": hash, "dry": false, "startedAt": 200, "trigger": {}, "status": "running", "steps": [], "done": { "n1": { "out": {}, "pin": "then" }, "n2": { "out": { "text": "x" }, "pin": "then" }, "n3": { "out": { "text": "t" }, "pin": "then" } }, "begun": { "n4": 7 } });
    std::fs::write(runs.join("200-bbbbbbbb.json"), cut2.to_string()).unwrap();
    // A run of an older version of the routine.
    let cut3 = json!({ "id": "cccccccc-3333", "routine": id, "hash": "old", "dry": false, "startedAt": 300, "status": "running", "steps": [], "done": {} });
    std::fs::write(runs.join("300-cccccccc.json"), cut3.to_string()).unwrap();
    runner.carry_on();
    let file = |n: &str| -> Value { serde_json::from_str(&read(runs.join(n))).unwrap() };
    let a = file("100-aaaaaaaa.json");
    assert_eq!((a["status"].clone(), a["resumed"].clone()), (json!("done"), json!(1)), "{a}");
    assert_eq!(fake.calls.lock().unwrap().clone(), vec![("read_file".to_string(), json!({ "path": "kept" }))]);
    let b = file("200-bbbbbbbb.json");
    assert_eq!((b["status"].clone(), b["failedAt"].clone()), (json!("failed"), json!("n4")), "{b}");
    assert!(b["error"].as_str().unwrap().starts_with("Bob was closed while \"Tap me on the shoulder\" was running, and it may have happened already"), "{b}");
    let c = file("300-cccccccc.json");
    assert_eq!((c["status"].clone(), c["error"].clone()), (json!("stopped"), json!("The routine changed, or Routines were off, while this run was cut off, so it wasn't carried on.")));
    assert!(read(h.root.join("home/inn/logbook.md")).contains("\"Carry\": carrying on a run that was cut off"));
}

/// A second start waits its turn behind the run going; Stop ends the run going (its Wait box wakes at once).
#[test]
fn the_queue_and_stop() {
    let h = home("queue", json!({}));
    let fake = Arc::new(Fake::default());
    fake.real_waits.store(true, Ordering::SeqCst);
    let runner = faked(&h, fake.clone());
    let nodes = json!([{ "id": "n1", "kind": "trigger.manual", "f": {} }, { "id": "n2", "kind": "wait", "f": { "seconds": "30" } }, { "id": "n3", "kind": "out.tap", "f": { "text": "{{n1.at}}" } }]);
    let id = routine(&h.brain, "Waits", nodes, json!([wire("n1", "then", "n2"), wire("n2", "then", "n3")]));
    let mut t1 = Map::new();
    t1.insert("n".into(), json!("first"));
    let Ok(Some(Started::Going(first))) = runner.start(&id, t1, true, false) else { panic!("didn't start") };
    wait_for("the first run to be live", || runner.live(&id).is_some());
    let mut t2 = Map::new();
    t2.insert("n".into(), json!("second"));
    assert!(matches!(runner.start(&id, t2, true, false), Ok(Some(Started::Queued(1)))));
    let t0 = Instant::now();
    assert_eq!(post(&h.brain, json!({ "stop": id })).body["stopped"], true);
    let run = first.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert_eq!((run["status"].clone(), run["error"].clone()), (json!("stopped"), json!("Stopped.")));
    // The second run started by itself after the first; stop it too.
    wait_for("the second run", || runner.live(&id).is_some_and(|r| r["trigger"]["n"] == "second"));
    runner.stop(&id);
    wait_for("the second run to end", || !runner.running(&id));
    assert!(fake.outs.lock().unwrap().is_empty());
    assert!(read(h.root.join("home/inn/logbook.md")).contains("\"Waits\" was stopped"));
    // Switching it off stops a run too.
    let Ok(Some(Started::Going(third))) = runner.start(&id, Map::new(), true, false) else { panic!() };
    wait_for("the third run", || runner.live(&id).is_some());
    assert_eq!(post(&h.brain, json!({ "id": id, "on": false })).status, 200);
    assert_eq!(third.recv_timeout(Duration::from_secs(10)).unwrap()["status"], "stopped");
}

/// The minute look: a time routine notes when it is due at its first look and starts once the time has come; a
/// folder routine notes what is there, then starts once per new file (a file named after something every JavaScript
/// object has never does, as in Node).
#[test]
fn the_minute_look_starts_routines() {
    let h = home("tick", json!({}));
    let fake = Arc::new(Fake::default());
    let clock = Arc::new(AtomicI64::new(1_796_306_700_000));
    let runner = {
        let f = fake.clone();
        let mut r = Runner::new(&h.brain, Box::new(move |_r, _v| f.clone() as Arc<dyn RunDeps>));
        let c = clock.clone();
        r.clock = Arc::new(move || c.load(Ordering::SeqCst) as f64);
        let r = Arc::new(r);
        assert!(h.brain.routines.set(r.clone()).is_ok());
        r
    };
    let timed = json!([{ "id": "n1", "kind": "trigger.time", "f": { "type": "interval", "everyMinutes": "10" } }, { "id": "n2", "kind": "out.tap", "f": { "text": "at {{n1.at}}" } }]);
    let tid = routine(&h.brain, "Every ten", timed, json!([wire("n1", "then", "n2")]));
    let drop = h.root.join("drop");
    std::fs::write(drop.join("old.txt"), "o").unwrap();
    let filed = json!([{ "id": "n1", "kind": "trigger.file", "f": { "folder": drop.to_string_lossy(), "pattern": "*.txt" } }, { "id": "n2", "kind": "out.tap", "f": { "text": "{{n1.name}}" } }]);
    let fid = routine(&h.brain, "New files", filed, json!([wire("n1", "then", "n2")]));
    // OKs set onAt with the computer's clock; the look counts from it.
    let state_file = h.root.join("home/inn/bob/routines/state.json");
    let mut st: Value = serde_json::from_str(&read(state_file.clone())).unwrap();
    st[&tid]["onAt"] = json!(clock.load(Ordering::SeqCst));
    std::fs::write(&state_file, st.to_string()).unwrap();
    assert_eq!(runner.tick(), 0);
    let st: Value = serde_json::from_str(&read(state_file.clone())).unwrap();
    assert_eq!(st[&tid]["nextDue"], json!(1_796_306_700_000i64 + 600_000));
    assert_eq!(st[&fid]["seen"].as_object().unwrap().keys().collect::<Vec<_>>(), vec!["old.txt"]);
    std::fs::write(drop.join("new.txt"), "n").unwrap();
    std::fs::write(drop.join("toString.txt"), "n").unwrap();
    std::fs::write(drop.join("toString"), "n").unwrap();
    std::fs::write(drop.join("skip.txt.part"), "n").unwrap();
    clock.fetch_add(601_000, Ordering::SeqCst);
    assert_eq!(runner.tick(), 3);
    let mut outs = fake.wait_outs(3);
    outs.sort();
    assert_eq!(outs[0], "tap=at 12/3/2026, 2:15:01\u{202F}PM");
    assert_eq!(outs[1], "tap=new.txt");
    assert_eq!(outs[2], "tap=toString.txt");
    let st: Value = serde_json::from_str(&read(state_file.clone())).unwrap();
    assert_eq!(st[&tid]["nextDue"], json!(1_796_306_700_000i64 + 601_000 + 600_000));
    // Nothing more until the next file or time. A run has ended once its line is in the logbook; the folder's second
    // run waits behind its first, so the routine is not running for a moment between them.
    let book = h.root.join("home").join("inn").join("logbook.md");
    wait_for("the runs to end", || {
        let b = read(book.clone());
        b.matches("\"Every ten\" ran").count() == 1 && b.matches("\"New files\" ran").count() == 2 && !runner.running(&tid) && !runner.running(&fid)
    });
    assert_eq!(fake.outs.lock().unwrap().len(), 3);
    assert_eq!(runner.tick(), 0);
    // toString.txt started its run above; only a name that is itself such a word is skipped (the next test).
    std::fs::write(h.root.join("home/inn/bob/settings.json"), r#"{ "hands": { "enabled": true, "routines": { "on": true } }, "quietHours": { "on": true, "from": "00:00", "to": "00:00" } }"#).unwrap();
    clock.fetch_add(3_600_000, Ordering::SeqCst);
    assert_eq!(runner.tick(), 0, "quiet hours hold every routine");
}

/// A file named exactly like something every JavaScript object has never starts a folder routine (Node's `in`).
#[test]
fn a_file_named_like_an_object_key_never_starts_a_routine() {
    let h = home("proto", json!({}));
    let fake = Arc::new(Fake::default());
    let runner = faked(&h, fake.clone());
    let drop = h.root.join("drop");
    let filed = json!([{ "id": "n1", "kind": "trigger.file", "f": { "folder": drop.to_string_lossy() } }, { "id": "n2", "kind": "out.tap", "f": { "text": "{{n1.name}}" } }]);
    let fid = routine(&h.brain, "Any file", filed, json!([wire("n1", "then", "n2")]));
    assert_eq!(runner.tick(), 0);
    std::fs::write(drop.join("constructor"), "n").unwrap();
    std::fs::write(drop.join("plain"), "n").unwrap();
    assert_eq!(runner.tick(), 1);
    wait_for("the run", || !fake.outs.lock().unwrap().is_empty() && !runner.running(&fid));
    assert_eq!(*fake.outs.lock().unwrap(), vec!["tap=plain"]);
}

/// A fake model server on this computer: /health, and a streamed answer to every chat request, which it keeps.
fn model_server(answer: &'static str, bodies: Arc<Mutex<Vec<Value>>>, stop: Arc<AtomicBool>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match l.accept() {
                Ok((s, _)) => {
                    let b = bodies.clone();
                    std::thread::spawn(move || serve(s, answer, &b));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    port
}

fn serve(mut s: TcpStream, answer: &str, bodies: &Mutex<Vec<Value>>) {
    let _ = s.set_nonblocking(false);
    let mut raw = Vec::new();
    let mut buf = [0u8; 65536];
    let (head, body) = loop {
        let Ok(n) = s.read(&mut buf) else { return };
        if n == 0 {
            return;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..at]).to_string();
            let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
            while raw.len() < at + 4 + len {
                let Ok(n) = s.read(&mut buf) else { return };
                if n == 0 {
                    return;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            break (head, String::from_utf8_lossy(&raw[at + 4..at + 4 + len]).to_string());
        }
    };
    if head.contains("GET /health") {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}");
        return;
    }
    bodies.lock().unwrap().push(serde_json::from_str(&body).unwrap_or(Value::Null));
    let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n");
    for part in [answer, ""] {
        let o = if part.is_empty() { json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }) } else { json!({ "choices": [{ "delta": { "content": part } }] }) };
        let line = format!("data: {o}\n\n");
        let _ = write!(s, "{:x}\r\n{line}\r\n", line.len());
    }
    let line = "data: [DONE]\n\n";
    let _ = write!(s, "{:x}\r\n{line}\r\n0\r\n\r\n", line.len());
}

/// "Ask the brain" asks the small brain (with thinking off and no tools), takes its words without any thinking, and
/// says so plainly when no small brain is picked.
#[test]
fn the_small_brain_answers_a_brain_step() {
    let mut h = home("brain", json!({ "sessionBrains": { "small": "tiny-brain" } }));
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let port = model_server("<think>hmm</think> Yes, it says so.", bodies.clone(), stop.clone());
    h.brain.agent_engine = Some(port);
    let nodes = json!([
        { "id": "n1", "kind": "trigger.manual", "f": {} },
        { "id": "n2", "kind": "brain", "f": { "question": "Is it late?", "input": "The bill is late.", "answer": "yesno" } },
        { "id": "n3", "kind": "if", "f": { "test": "yes", "value": "{{n2.yes}}" } },
        { "id": "n4", "kind": "out.file", "f": { "name": "answer.txt", "text": "{{n2.answer}}" } }
    ]);
    let id = routine(&h.brain, "Ask", nodes, json!([wire("n1", "then", "n2"), wire("n2", "then", "n3"), wire("n3", "yes", "n4")]));
    let r = post(&h.brain, json!({ "runNow": id }));
    let run = ended_run(&h, &id, r.body["run"]["id"].as_str().unwrap());
    stop.store(true, Ordering::SeqCst);
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(read(h.root.join("out/Ask/answer.txt")), "Yes, it says so.");
    let sent = bodies.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let b = &sent[0];
    assert_eq!(b["model"], "tiny-brain");
    assert!(b.get("tools").is_none());
    assert_eq!(b["stream"], true);
    assert!(b.to_string().contains("\"enable_thinking\":false"), "thinking is off for an answer step: {b}");
    assert_eq!(b["messages"][1]["content"], "QUESTION: Is it late?\n\nTEXT:\nThe bill is late.");
    assert!(b["messages"][0]["content"].as_str().unwrap().contains("Answer with \"yes\" or \"no\" first"));
    // No small brain picked: the step fails with Node's words (tried twice, as a brain step is safe to repeat).
    std::fs::write(h.root.join("home/inn/bob/settings.json"), r#"{ "hands": { "enabled": true, "routines": { "on": true } }, "sessionBrains": { "small": "", "gaming": "" } }"#).unwrap();
    let r = post(&h.brain, json!({ "runNow": id }));
    let run = ended_run(&h, &id, r.body["run"]["id"].as_str().unwrap());
    assert_eq!(run["error"], "No small brain is picked (Settings, Brains), so \"Ask the brain\" steps can't run.");
    assert_eq!(run["steps"][1]["tries"], 2);
}

/// The real tool runner in a routine: the notice board gets its item, and calculate gets its sum under the tool's own
/// name (in Bob the step's field, expression, isn't one the tool reads, so it always failed). A sum that can't be
/// worked out fails the step after its second try.
#[test]
fn tool_steps_use_bobs_tool_runner() {
    let h = home("tools", json!({}));
    let nodes = json!([
        { "id": "n1", "kind": "trigger.manual", "f": {} },
        { "id": "n2", "kind": "out.notice", "f": { "text": "Water the plants" } },
        { "id": "n3", "kind": "tool", "f": { "tool": "calculate", "expression": "1+1" } },
        { "id": "n4", "kind": "tool", "f": { "tool": "calculate", "expression": "one and one" } }
    ]);
    let id = routine(&h.brain, "Board", nodes, json!([wire("n1", "then", "n2"), wire("n2", "then", "n3"), wire("n3", "then", "n4")]));
    let r = post(&h.brain, json!({ "runNow": id }));
    let run = ended_run(&h, &id, r.body["run"]["id"].as_str().unwrap());
    let board = read(h.root.join("home/inn/notice-board.md"));
    assert!(board.contains("Water the plants"), "{board}\n{run}");
    assert_eq!((run["status"].clone(), run["failedAt"].clone()), (json!("failed"), json!("n4")), "{run}");
    assert!(run["steps"][2]["out"]["text"].as_str().unwrap().contains("= 2"), "{run}");
    assert_eq!(run["steps"].as_array().unwrap().last().unwrap()["tries"], 2, "{run}");
    let book = read(h.root.join("home").join("inn").join("logbook.md"));
    assert!(book.contains("| calculate: "), "{book}");
}

/// A tool step that can't be used right now answers as Node's runToolNow does: Web search off is the Set it up card's
/// words (not an error, so the step goes on with them), a Hand that is off says so (also not an error), a More tools
/// switch that is off is "can't be used", and Read email with no account says so.
#[test]
fn tool_steps_that_cannot_run_now() {
    let h = home("unusable", json!({ "moreTools": { "compareFiles": false, "email": true } }));
    let step = |name: &str, tool: &str, f: Value| {
        let mut f = f;
        f["tool"] = json!(tool);
        let nodes = json!([{ "id": "n1", "kind": "trigger.manual", "f": {} }, { "id": "n2", "kind": "tool", "f": f }]);
        let id = routine(&h.brain, name, nodes, json!([wire("n1", "then", "n2")]));
        let r = post(&h.brain, json!({ "runNow": id }));
        ended_run(&h, &id, r.body["run"]["id"].as_str().unwrap())
    };
    let run = step("Web", "web_search", json!({ "query": "weather" }));
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(run["steps"][1]["out"]["text"], "Not on yet: \"Web search\" stays off until Tester presses Switch it on on the card under this chat. Say what it does in one line; you can do it after the press. Don't say it's on.", "{run}");
    let run = step("Office", "office_read", json!({ "path": "/x.docx" }));
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(run["steps"][1]["out"]["text"], "The \"Office documents and converting\" Hand is off. Tester can turn it on in Settings, Hands.", "{run}");
    let run = step("Compare", "compare_files", json!({ "a": "/a.txt", "b": "/b.txt" }));
    assert_eq!((run["status"].clone(), run["error"].clone()), (json!("failed"), json!("compare_files can't be used on this replicant matrix right now.")), "{run}");
    let run = step("Mail", "read_email", json!({ "days": "1" }));
    assert_eq!((run["status"].clone(), run["error"].clone()), (json!("failed"), json!("No email account is set up. Settings, Connectors, Email account: enter the mail server and your address.")), "{run}");
    let book = read(h.root.join("home").join("inn").join("logbook.md"));
    assert!(book.contains("offered to switch on web"), "{book}");
}

/// compare_files through Bob's tool runner (as the agent runs it too): the changes in Node's words, the same file, a
/// file outside the readable folders, two documents by their words and a broken one (doc-text.js; the answers are
/// Node's own for these files), and the routine's own fields (a and b, which Bob's tool doesn't read).
#[test]
fn compare_files_through_the_tool_runner() {
    use lightsmith_brain::routine_run::call_tool;
    let h = home("compare", json!({ "moreTools": { "compareFiles": true } }));
    let drop = h.root.join("drop");
    let other = h.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(h.root.join("config.json"), serde_json::to_string(&json!({ "routinesOut": h.root.join("out"), "readRoots": [drop] })).unwrap()).unwrap();
    std::fs::write(drop.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(drop.join("b.txt"), "one\r\n2\r\n").unwrap();
    std::fs::write(drop.join("c.docx"), "PK").unwrap();
    std::fs::write(other.join("d.txt"), "x").unwrap();
    let docs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("docs");
    for f in ["minutes.docx", "minutes.odt"] {
        std::fs::copy(docs.join(f), drop.join(f)).unwrap();
    }
    let p = |f: &PathBuf| f.to_string_lossy().to_string();
    let (text, ok) = call_tool(&h.brain, "compare_files", &json!({ "first": p(&drop.join("a.txt")), "second": p(&drop.join("b.txt")) }));
    assert!(ok, "{text}");
    assert_eq!(text, "1 line changed, 0 added, 0 taken out, in 1 place.\nKey: \"~\" a changed line, with [-old words-] {+new words+}; \"+\" added; \"-\" taken out; plain lines are around the change.\n\n@ first file line 2, second file line 2\n  one\n~ [-two-]{+2+}\n  \n\nSay what changed in plain words, most important first. Don't paste this list back.");
    let (text, _) = call_tool(&h.brain, "compare_files", &json!({ "first": p(&drop.join("a.txt")), "second": p(&drop.join("a.txt")) }));
    assert_eq!(text, "a.txt and a.txt are the same, word for word.");
    let (text, ok) = call_tool(&h.brain, "compare_files", &json!({ "first": p(&drop.join("a.txt")), "second": p(&other.join("d.txt")) }));
    assert_eq!((text, ok), (format!("Error: I'm not allowed to read {}.", p(&other.join("d.txt"))), false));
    let (text, _) = call_tool(&h.brain, "compare_files", &json!({ "first": p(&drop.join("c.docx")), "second": p(&drop.join("a.txt")) }));
    assert_eq!(text, "Error: That file is damaged or isn't really the kind its name says (no zip directory).");
    let (text, ok) = call_tool(&h.brain, "compare_files", &json!({ "first": p(&drop.join("minutes.docx")), "second": p(&drop.join("minutes.odt")) }));
    assert!(ok, "{text}");
    assert_eq!(text, "1 line changed, 3 added, 3 taken out, in 2 places.\nKey: \"~\" a changed line, with [-old words-] {+new words+}; \"+\" added; \"-\" taken out; plain lines are around the change.\n\n@ first file line 6, second file line 6\n  Buy two brass lanterns for the north path.\n~ Move the spring walk to the first [-Saturday.-]{+Saturday1Weather permitting.+}\n+ .\n+ \n+ Table: Budget\n  Line\tCost\tNote\n\n@ first file line 12, second file line 15\n  Spaces: three of them.\n- \n- Notes:\n- Weather permitting.\n\nSay what changed in plain words, most important first. Don't paste this list back.");
    let (text, ok) = call_tool(&h.brain, "compare_files", &json!({ "a": p(&drop.join("a.txt")), "b": p(&drop.join("b.txt")) }));
    assert!(ok && text.starts_with("1 line changed, 0 added"), "{text}");
    let book = read(h.root.join("home").join("inn").join("logbook.md"));
    assert!(book.contains("compare: a.txt with b.txt"), "{book}");
}

/// query_data and make_chart through Bob's tool runner: a look at a CSV, a SELECT that would change it refused, one
/// that reads run on the CSV's table, a chart from a table saved in the painter folder, and the routine's own fields (path, which
/// Bob's tools don't read; without a query the file is looked at).
#[test]
fn data_and_charts_through_the_tool_runner() {
    use lightsmith_brain::routine_run::call_tool;
    let h = home("data", json!({ "moreTools": { "dataQuery": true, "charts": true } }));
    let drop = h.root.join("drop");
    std::fs::write(h.root.join("config.json"), serde_json::to_string(&json!({ "routinesOut": h.root.join("out"), "readRoots": [drop] })).unwrap()).unwrap();
    let csv = drop.join("sales.csv");
    std::fs::write(&csv, "Month,Total sales\nJan,\"$1,200\"\nFeb,900\n").unwrap();
    let p = csv.to_string_lossy().to_string();
    let (text, ok) = call_tool(&h.brain, "query_data", &json!({ "file": p, "action": "look" }));
    assert!(ok, "{text}");
    assert_eq!(text, "CSV with 2 rows. Table: data. Columns (SQL name = heading): month = \"Month\", total_sales = \"Total sales\".\nFirst rows:\nmonth | total_sales\n--- | ---\nJan | 1200\nFeb | 900");
    let (text, _) = call_tool(&h.brain, "query_data", &json!({ "file": p, "action": "ask", "sql": "delete from data" }));
    assert_eq!(text, "Error: Only SELECT queries: this tool only reads.");
    let (text, _) = call_tool(&h.brain, "query_data", &json!({ "file": p, "action": "ask", "sql": "select * from data" }));
    assert_eq!(text, "2 rows:\nmonth | total_sales\n--- | ---\nJan | 1200\nFeb | 900");
    let (text, ok) = call_tool(&h.brain, "query_data", &json!({ "path": p, "sql": "select month from data" }));
    assert_eq!((text.as_str(), ok), ("2 rows:\nmonth\n---\nJan\nFeb", true));
    let (text, ok) = call_tool(&h.brain, "query_data", &json!({ "path": p }));
    assert!(ok && text.starts_with("CSV with 2 rows."), "{text}");
    let (text, ok) = call_tool(&h.brain, "make_chart", &json!({ "table": "a,b\nx,1\ny,2", "title": "Two" }));
    assert_eq!((text.as_str(), ok), ("Drew the bar chart \"Two\" from 2 rows. It shows in the chat with a Save as card (PNG, SVG or PDF). Say so in one line; don't list the numbers again unless asked.", true));
    let painted: Vec<PathBuf> = std::fs::read_dir(h.root.join("home").join("inn").join("painter")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(painted.len(), 1);
    assert_eq!(read(painted[0].clone()), "%% Two\nxychart-beta\n  title \"Two\"\n  x-axis [\"x\", \"y\"]\n  y-axis \"b\"\n  bar [1, 2]\n");
    let (text, ok) = call_tool(&h.brain, "make_chart", &json!({ "file": p }));
    assert!(ok && text.starts_with("Drew the bar chart \"Chart\" from 2 rows."), "{text}");
    let (text, ok) = call_tool(&h.brain, "make_chart", &json!({ "path": p, "kind": "pie", "title": "T" }));
    assert!(ok && text.starts_with("Drew the pie chart \"T\" from 2 rows."), "{text}");
}

/// The groups' background work starts only when asked, and ends with the brain; a run going when the brain stops is
/// left as it was, to carry on at the next start, as when Bob closes.
#[test]
fn loops_start_with_their_group_and_stop_with_the_brain() {
    let h = home("loops", json!({}));
    h.brain.start_groups(&[]);
    assert_eq!(h.brain.loops.running(), 0);
    let fake = Arc::new(Fake::default());
    fake.real_waits.store(true, Ordering::SeqCst);
    let runner = faked(&h, fake.clone());
    h.brain.start_groups(&["routines-run".to_string()]);
    assert_eq!(h.brain.loops.running(), 1);
    let nodes = json!([{ "id": "n1", "kind": "trigger.manual", "f": {} }, { "id": "n2", "kind": "wait", "f": { "seconds": "600" } }, { "id": "n3", "kind": "out.tap", "f": { "text": "x" } }]);
    let id = routine(&h.brain, "Long", nodes, json!([wire("n1", "then", "n2"), wire("n2", "then", "n3")]));
    let Ok(Some(Started::Going(_rx))) = runner.start(&id, Map::new(), true, false) else { panic!() };
    wait_for("the run", || runner.live(&id).is_some_and(|r| r["begun"].get("n2").is_some()));
    let t0 = Instant::now();
    h.brain.stop();
    assert!(t0.elapsed() < Duration::from_secs(5), "stopping took {:?}", t0.elapsed());
    assert_eq!(h.brain.loops.running(), 0);
    let dir = h.root.join(format!("home/inn/bob/routines/runs/{id}"));
    let f = std::fs::read_dir(&dir).unwrap().flatten().next().unwrap().path();
    let run: Value = serde_json::from_str(&read(f)).unwrap();
    assert_eq!(run["status"], "running", "{run}");
    assert!(fake.outs.lock().unwrap().is_empty());
    assert_eq!(view(&h, &id)["lastRun"], Value::Null);
}

/// The brain's way to the web, faked: made-up sites only, and every address asked is written down.
struct FakeWeb(Mutex<Vec<String>>);

impl lightsmith_brain::outside::Fetch for FakeWeb {
    fn open(&self, _method: &str, url: &str, _headers: &[(String, String)], _cut: &Arc<lightsmith_brain::outside::Cut>) -> Result<lightsmith_brain::outside::Opened, String> {
        self.0.lock().unwrap().push(url.to_string());
        let (status, kind, body) = match url {
            "https://lights.example/page" => (200, "text/html", "<html><head><title>Lamps</title></head><body><nav>Menu</nav><p>The harbour lamps are lit at dusk.</p></body></html>".to_string()),
            u if u.starts_with("https://html.duckduckgo.com/html/?q=harbour%20lamps") => (200, "text/html", r#"<a rel="nofollow" class="result__a" href="https://lights.example/page">Harbour <b>lamps</b></a><a class="result__snippet" href="x">Lit at dusk.</a>"#.to_string()),
            _ => (404, "text/plain", "no such fake page".to_string()),
        };
        Ok(lightsmith_brain::outside::Opened { status, headers: vec![("content-type".into(), kind.into())], body: Box::new(std::io::Cursor::new(body.into_bytes())) })
    }
}

/// fetch_page and web_search as routine steps, with Web search on: through the brain's Fetch (here a fake), the page's
/// own words and the search results in Node's words, and the home-network check.
#[test]
fn web_steps_read_through_the_brains_fetch() {
    let mut h = home("web", json!({ "webSearch": true }));
    let web = Arc::new(FakeWeb(Mutex::new(Vec::new())));
    h.brain.fetch = web.clone();
    let step = |name: &str, tool: &str, f: Value| {
        let mut f = f;
        f["tool"] = json!(tool);
        let nodes = json!([{ "id": "n1", "kind": "trigger.manual", "f": {} }, { "id": "n2", "kind": "tool", "f": f }]);
        let id = routine(&h.brain, name, nodes, json!([wire("n1", "then", "n2")]));
        let r = post(&h.brain, json!({ "runNow": id }));
        ended_run(&h, &id, r.body["run"]["id"].as_str().unwrap())
    };
    let run = step("Page", "fetch_page", json!({ "url": "https://lights.example/page" }));
    assert_eq!(run["status"], "done", "{run}");
    let text = run["steps"][1]["out"]["text"].as_str().unwrap_or("").to_string();
    assert!(text.contains("# Lamps\n\nThe harbour lamps are lit at dusk.") && !text.contains("Menu"), "{text}");
    let run = step("Search", "web_search", json!({ "query": "harbour lamps" }));
    assert_eq!(run["status"], "done", "{run}");
    let text = run["steps"][1]["out"]["text"].as_str().unwrap_or("").to_string();
    assert!(text.contains("1. Harbour lamps\n   https://lights.example/page\n   Lit at dusk."), "{text}");
    let run = step("Home", "fetch_page", json!({ "url": "http://192.168.1.1/" }));
    assert_eq!((run["status"].clone(), run["error"].clone()), (json!("failed"), json!("I don't open addresses on the home network.")), "{run}");
    let asked = web.0.lock().unwrap().clone();
    assert_eq!(asked, ["https://lights.example/page", "https://html.duckduckgo.com/robots.txt", "https://html.duckduckgo.com/html/?q=harbour%20lamps"], "{asked:?}");
}

/// Move, copy or tidy files, Convert a file, Read an office file, Read the calendar, Search files and a saved command
/// as routine steps: each through its own check, so the folders and the switches hold.
#[test]
fn the_hands_work_as_routine_steps() {
    use lightsmith_brain::routine_run::call_tool;
    let h = home("hands", json!({ "moreTools": { "calendar": true } }));
    let drop = h.root.join("drop");
    let p = |f: &str| drop.join(f).to_string_lossy().to_string();
    let hands = json!({ "enabled": true, "folders": [drop], "files": { "on": true }, "office": { "on": true }, "run": { "on": true }, "routines": { "on": true } });
    std::fs::write(h.root.join("config.json"), json!({ "routinesOut": h.root.join("out"), "readRoots": [drop] }).to_string()).unwrap();
    let ics = drop.join("mine.ics");
    std::fs::write(&ics, "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20200101T090000Z\r\nRRULE:FREQ=DAILY\r\nSUMMARY:Stand-up\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n").unwrap();
    std::fs::write(h.root.join("home/inn/bob/settings.json"), json!({ "hands": hands, "moreTools": { "calendar": true, "calendars": [{ "id": "c1", "name": "Mine", "kind": "file", "file": ics }] } }).to_string()).unwrap();
    std::fs::write(drop.join("a.txt"), "needle").unwrap();
    std::fs::write(drop.join("b.txt"), "b").unwrap();
    let (text, ok) = call_tool(&h.brain, "file_hands", &json!({ "action": "copy", "from": format!("{}\n{}", p("a.txt"), p("b.txt")), "to": p("kept") }));
    assert!(ok && text.contains("2 done."), "{text}");
    assert_eq!(read(drop.join("kept").join("a.txt")), "needle");
    let (text, ok) = call_tool(&h.brain, "file_hands", &json!({ "action": "move", "from": p("a.txt"), "to": h.root.join("home").to_string_lossy() }));
    assert!(!ok && drop.join("a.txt").is_file(), "outside the ticked folders: {text}");
    let (text, ok) = call_tool(&h.brain, "search_files", &json!({ "query": "needle", "folder": drop.to_string_lossy() }));
    assert!(ok && text.contains("a.txt"), "{text}");
    let (text, ok) = call_tool(&h.brain, "read_calendar", &json!({ "days": 1 }));
    assert!(ok && text.contains("Stand-up"), "{text}");
    // No office program on the made-up computer: the steps say what is missing.
    for (tool, args) in [("convert_file", json!({ "path": p("b.txt"), "to": "pdf" })), ("office_read", json!({ "path": p("b.docx") }))] {
        let (text, ok) = call_tool(&h.brain, tool, &args);
        assert!(!ok && !text.contains("not ported"), "{tool}: {text}");
    }
    let (text, ok) = call_tool(&h.brain, "run_recipe", &json!({ "name": "build" }));
    assert!(!ok && text.contains("build"), "{text}");
    let book = read(h.root.join("home").join("inn").join("logbook.md"));
    assert!(book.contains("routine step, OK'd on the routine's card: "), "{book}");
}

/// A page whose words the test changes.
struct OnePage(Mutex<&'static str>);
impl lightsmith_brain::outside::Fetch for OnePage {
    fn open(&self, _m: &str, _u: &str, _h: &[(String, String)], _c: &Arc<lightsmith_brain::outside::Cut>) -> Result<lightsmith_brain::outside::Opened, String> {
        Ok(lightsmith_brain::outside::Opened { status: 200, headers: vec![("content-type".into(), "text/html".into())], body: Box::new(std::io::Cursor::new(self.0.lock().unwrap().as_bytes().to_vec())) })
    }
}

/// "Web page changes": the first look notes what the page says; later looks, no sooner than its hours, start the
/// routine when the part it watches changed.
#[test]
fn a_page_change_starts_a_routine() {
    let mut h = home("page", json!({}));
    let page = Arc::new(OnePage(Mutex::new("<b>Price</b> $10")));
    h.brain.fetch = page.clone();
    let fake = Arc::new(Fake::default());
    let clock = Arc::new(AtomicI64::new(1_796_306_700_000));
    let (f, c) = (fake.clone(), clock.clone());
    let mut r = Runner::new(&h.brain, Box::new(move |_r, _v| f.clone() as Arc<dyn RunDeps>));
    r.clock = Arc::new(move || c.load(Ordering::SeqCst) as f64);
    let runner = Arc::new(r);
    assert!(h.brain.routines.set(runner.clone()).is_ok());
    let nodes = json!([{ "id": "n1", "kind": "trigger.page", "f": { "url": "https://shop.example/", "find": "price", "hours": 2 } }, { "id": "n2", "kind": "out.tap", "f": { "text": "{{n1.before}} > {{n1.now}}" } }]);
    routine(&h.brain, "Price", nodes, json!([wire("n1", "then", "n2")]));
    assert_eq!(runner.tick(), 0);
    *page.0.lock().unwrap() = "<b>Price</b> $8";
    clock.fetch_add(3_600_000, Ordering::SeqCst);
    assert_eq!(runner.tick(), 0, "looked at an hour ago");
    clock.fetch_add(3_600_000, Ordering::SeqCst);
    assert_eq!(runner.tick(), 1);
    assert_eq!(fake.wait_outs(1), ["tap=Price $10 > Price $8"]);
    clock.fetch_add(7_200_000, Ordering::SeqCst);
    assert_eq!(runner.tick(), 0);
}

/// A fake Ollama on this computer: what is loaded, what the model can do, and a reply in two lines.
fn ollama(asked: Arc<Mutex<Vec<(String, Value)>>>, reply: &'static str, stop: Arc<AtomicBool>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut loaded = false;
        while !stop.load(Ordering::SeqCst) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            s.set_nonblocking(false).unwrap();
            let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
            let (path, body) = loop {
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break (String::new(), Value::Null);
                }
                raw.extend_from_slice(&buf[..n]);
                let t = String::from_utf8_lossy(&raw).to_string();
                let Some((head, body)) = t.split_once("\r\n\r\n") else { continue };
                let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                if body.len() >= len {
                    break (head.split(' ').nth(1).unwrap_or("").to_string(), serde_json::from_str(body).unwrap_or(Value::Null));
                }
            };
            let out = match path.as_str() {
                "/api/ps" if loaded => json!({ "models": [{ "name": "tiny:latest", "size_vram": 0 }] }).to_string(),
                "/api/ps" => json!({ "models": [] }).to_string(),
                "/api/show" => json!({ "capabilities": ["completion", "thinking"] }).to_string(),
                "/api/chat" => {
                    loaded = true;
                    reply.to_string()
                }
                _ => {
                    loaded = false;
                    "{}".into()
                }
            };
            asked.lock().unwrap().push((path, body));
            let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}", out.len());
        }
    });
    port
}

/// "Ask the model" with Ollama as the engine: on the processor, thinking off, the streamed reply put together, and the
/// model let go after when it wasn't loaded before. Ollama's own error and an Ollama that isn't there are said.
#[test]
fn ollama_answers_a_brain_step() {
    use lightsmith_brain::routine_run::ask_brain;
    let h = home("ollama", json!({ "sessionBrains": { "small": "tiny" } }));
    let stop = Arc::new(AtomicBool::new(false));
    let engines = lightsmith_brain::engine::Engines::on("linux".to_string());
    let ask = |port: u16| {
        std::fs::write(h.root.join("config.json"), json!({ "engine": "ollama", "ollamaUrl": format!("http://127.0.0.1:{port}/") }).to_string()).unwrap();
        ask_brain(&h.brain, &engines, "Is it late?", "The bill is late.", true, &Halt::new(h.brain.loops.clone()))
    };
    let asked = Arc::new(Mutex::new(Vec::new()));
    let port = ollama(asked.clone(), "{\"message\":{\"content\":\"<think>x</think>Yes, \"}}\nodd\n{\"message\":{\"content\":\"late.\"},\"done\":true}\n", stop.clone());
    assert_eq!(ask(port).unwrap(), "Yes, late.");
    let sent = asked.lock().unwrap().clone();
    assert_eq!(sent.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["/api/ps", "/api/show", "/api/chat", "/api/ps", "/api/generate"]);
    let b = &sent[2].1;
    assert_eq!((b["model"].clone(), b["think"].clone(), b["stream"].clone(), b["options"].clone()), (json!("tiny"), json!(false), json!(true), json!({ "num_gpu": 0 })));
    assert_eq!(b["messages"][1]["content"], "QUESTION: Is it late?\n\nTEXT:\nThe bill is late.");
    assert_eq!(sent[4].1, json!({ "model": "tiny:latest", "prompt": "", "keep_alive": 0 }));
    let port = ollama(asked.clone(), "{\"error\":\"no such model\"}\n", stop.clone());
    assert_eq!(ask(port).unwrap_err(), "Ollama: no such model");
    // A reply cut off before its end isn't an answer.
    let port = ollama(asked.clone(), "{\"message\":{\"content\":\"Yes\"}}\n", stop.clone());
    assert!(ask(port).unwrap_err().starts_with("Ollama didn't answer"));
    stop.store(true, Ordering::SeqCst);
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert_eq!(ask(gone).unwrap_err(), format!("Ollama didn't answer (http://127.0.0.1:{gone}). Check that it is running."));
}
