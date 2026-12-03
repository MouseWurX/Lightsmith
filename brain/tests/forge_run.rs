// Starting and stopping a Forge run from the Lab, and the Hugging Face lookup (forge_run.rs, procs.rs).
//
// Nothing here rents, starts a real Forge or reaches the internet: processes go through a fake `Outside` that keeps
// what it was asked, Hugging Face is a small HTTP server on 127.0.0.1 that stops when its test ends, and the one test
// of the real process calls starts Lightsmith's own stand-in program. Keys are made up.

use lightsmith_brain::outside::{Cut, Fetch, Opened, Outside, Plain};
use lightsmith_brain::procs::{Launch, OnExit};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const KEY: &str = "made-up-rental-key-0000";
const HF: &str = "made-up-hf-token-0000";

// ---------------------------------------------------------------- a fake Hugging Face on this computer

/// One answer: status, extra header lines and body, by path.
type Answers = Vec<(String, u16, String, String)>;
/// What the fake was asked: the path and the Authorization header, if any.
type Asked = Arc<Mutex<Vec<(String, Option<String>)>>>;

struct FakeHf {
    port: u16,
    stop: Arc<AtomicBool>,
    asked: Asked,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for FakeHf {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port)); // wakes the accept loop so it can see the stop
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn fake_hf(answers: Answers) -> FakeHf {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let asked: Asked = Arc::new(Mutex::new(vec![]));
    let (s2, a2) = (stop.clone(), asked.clone());
    let thread = std::thread::spawn(move || {
        for s in l.incoming() {
            if s2.load(Ordering::SeqCst) {
                break;
            }
            let Ok(s) = s else { continue };
            answer(s, &answers, &a2);
        }
    });
    FakeHf { port, stop, asked, thread: Some(thread) }
}

fn answer(mut s: TcpStream, answers: &Answers, asked: &Mutex<Vec<(String, Option<String>)>>) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut first = String::new();
    if r.read_line(&mut first).is_err() {
        return;
    }
    let mut auth = None;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("authorization") {
                auth = Some(v.trim().to_string());
            }
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
    asked.lock().unwrap().push((path.clone(), auth));
    let (status, extra, body) = answers.iter().find(|(p, ..)| *p == path).map(|(_, s, e, b)| (*s, e.clone(), b.clone())).unwrap_or((404, String::new(), "{}".into()));
    let _ = s.write_all(format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{extra}\r\n{body}", body.len()).as_bytes());
}

/// Every https://huggingface.co/ address goes to the fake; anything else is refused.
struct ToFake(u16);
impl Fetch for ToFake {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        let rest = url.strip_prefix("https://huggingface.co/").ok_or("not the fake's address")?;
        Plain.open(method, &format!("http://127.0.0.1:{}/{rest}", self.0), headers, cut)
    }
}

// ---------------------------------------------------------------- a fake computer for the Forge's processes

#[derive(Default)]
struct Procs {
    launched: Mutex<Vec<Launch>>,
    alive: Mutex<BTreeSet<u32>>,
    killed: Mutex<Vec<u32>>,
    ran: Mutex<Vec<Launch>>,
    /// The importer's exit code; it "runs" by writing the copy of the plan without hf_lessons first, unless false.
    importer: Mutex<Option<(i32, bool)>>,
}

struct FakeOutside(Arc<Procs>);

impl Outside for FakeOutside {
    fn run(&self, _file: &str, _args: &[String], _timeout: Duration) -> Option<String> {
        None
    }
    fn get(&self, _url: &str, _headers: &[(String, String)]) -> Result<lightsmith_brain::outside::WebReply, String> {
        Err("no web here".into())
    }
    fn launch(&self, l: &Launch, on_exit: OnExit) -> Result<u32, String> {
        let mut list = self.0.launched.lock().unwrap();
        list.push(l.clone());
        let pid = 4000 + list.len() as u32;
        drop(list);
        if l.args.first().is_some_and(|a| a.ends_with("import-lessons.mjs")) {
            let (code, convert) = self.0.importer.lock().unwrap().unwrap_or((0, true));
            if convert {
                let plan = PathBuf::from(&l.args[2]);
                let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&plan).unwrap()).unwrap();
                v.as_object_mut().unwrap().remove("hf_lessons");
                v["extra_lessons"] = json!(["brought-in.jsonl"]);
                std::fs::write(&plan, v.to_string()).unwrap();
            }
            std::thread::spawn(move || on_exit(Some(code)));
        } else {
            self.0.alive.lock().unwrap().insert(pid);
        }
        Ok(pid)
    }
    fn alive(&self, pid: u32) -> bool {
        self.0.alive.lock().unwrap().contains(&pid)
    }
    fn kill(&self, pid: u32) {
        self.0.killed.lock().unwrap().push(pid);
        self.0.alive.lock().unwrap().remove(&pid);
    }
    fn run_in(&self, l: &Launch, _timeout: Option<Duration>) -> (i32, String) {
        self.0.ran.lock().unwrap().push(l.clone());
        (0, String::new())
    }
}

// ---------------------------------------------------------------- a home

struct TestHome {
    root: PathBuf,
    brain: Brain,
    procs: Arc<Procs>,
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl TestHome {
    fn lab(&self) -> PathBuf {
        self.root.join("home").join("inn").join("bob").join("lab")
    }
    fn forge(&self) -> PathBuf {
        self.root.join("model-lab")
    }
    fn live(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.lab().join("forge-live.json")).unwrap()).unwrap()
    }
    fn plan(&self, id: &str, v: Value) {
        std::fs::create_dir_all(self.lab().join("forge-plans")).unwrap();
        std::fs::write(self.lab().join("forge-plans").join(format!("{id}.json")), serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }
}

fn home(tag: &str, settings: Value, env: &[(&str, &str)], hf_port: u16) -> TestHome {
    let root = std::env::temp_dir().join(format!("ls-forge-run-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::create_dir_all(root.join("model-lab/forge")).unwrap();
    std::fs::create_dir_all(root.join("model-lab/out/forge")).unwrap();
    std::fs::write(root.join("model-lab/forge/forge.mjs"), "// stand-in: never run by the tests\n").unwrap();
    std::fs::write(root.join("config.json"), json!({ "forgeDir": root.join("model-lab").to_string_lossy() }).to_string()).unwrap();
    std::fs::write(root.join("home/inn/bob/settings.json"), serde_json::to_string_pretty(&settings).unwrap()).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    let mut m = Machine::test();
    for (k, v) in env {
        m.env.insert(k.to_string(), v.to_string());
    }
    let mut brain = Brain::with_machine(h, m);
    let procs = Arc::new(Procs::default());
    brain.outside = Arc::new(FakeOutside(procs.clone()));
    brain.fetch = Arc::new(ToFake(hf_port));
    TestHome { root, brain, procs }
}

fn call(b: &Brain, method: &str, path: &str, body: Value) -> Reply {
    let mut c = Call::get(path);
    c.method = method.into();
    if method == "POST" {
        c.body = Some(body);
    }
    let groups: Vec<String> = ["forge", "forge-run", "forge-writes"].iter().map(|s| s.to_string()).collect();
    let r = find(&groups, method, c.path.as_str()).expect("a ported route");
    (r.handle)(b, &c)
}

fn ready_plan() -> Value {
    json!({ "run": "night-run", "hours_max": 6, "dollars_max": 20, "gpus": ["A100 80GB"], "rungs": [{ "name": "small", "hours": 2 }] })
}

fn wait_until(what: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !what() {
        assert!(t0.elapsed() < Duration::from_secs(20), "waited too long");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------- start and stop

#[test]
fn a_start_is_refused_as_the_card_refuses_it() {
    let h = home("refused", json!({}), &[], 9);
    h.plan("ready", ready_plan());
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "ready", "hours": 6, "dollars": 20 }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Starting Forge runs from the Lab is off. Turn on \"Let the Lab start Forge runs\" first.")));
    let h = home("refused-key", json!({ "labForgeStart": true }), &[], 9);
    h.plan("ready", ready_plan());
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "ready", "hours": 6, "dollars": 20 }));
    assert!(r.body["error"].as_str().unwrap().starts_with("There's no RUNPOD_API_KEY"), "{}", r.body);
    let h = home("refused-caps", json!({ "labForgeStart": true }), &[("RUNPOD_API_KEY", KEY)], 9);
    h.plan("ready", ready_plan());
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "ready", "hours": 7, "dollars": 20 }));
    assert_eq!(r.body["error"], "The caps changed since the card was shown. Look at the card again.");
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "nope", "hours": 6, "dollars": 20 }));
    assert_eq!(r.body["error"], "That plan isn't saved.");
    assert!(h.procs.launched.lock().unwrap().is_empty(), "nothing starts");
    // Stop with nothing started.
    let r = call(&h.brain, "POST", "/api/lab/forge/stop", json!({}));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("No Forge run was started from the Lab.")));
}

#[test]
fn a_run_starts_with_the_owner_s_yes_and_stops_only_its_own_card() {
    let h = home("start", json!({ "labForgeStart": true }), &[("RUNPOD_API_KEY", KEY), ("BOB_NODE", "/opt/node/bin/node")], 9);
    h.plan("ready", ready_plan());
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "ready", "hours": 6, "dollars": 20 }));
    assert_eq!((r.status, r.body.clone()), (200, json!({ "started": true })));
    let l = h.procs.launched.lock().unwrap()[0].clone();
    assert_eq!(l.exe, "/opt/node/bin/node");
    let forge = h.forge().join("forge");
    assert_eq!(l.args, vec![forge.join("forge.mjs").to_string_lossy().into_owned(), "--plan".into(), h.lab().join("forge-plans").join("ready.json").to_string_lossy().into_owned()]);
    assert_eq!(l.cwd, forge);
    assert_eq!(l.input.as_deref(), Some(&b"yes\n"[..]), "the press on the purchase card is the yes");
    assert!(l.detached);
    assert_eq!(l.env.get("RUNPOD_API_KEY").map(String::as_str), Some(KEY), "the key goes to the Forge's environment only");
    let live = h.live();
    assert_eq!(live["plan"], "ready");
    assert_eq!(live["pid"], 4001);
    assert_eq!((live["hours"].clone(), live["dollars"].clone(), live["planRun"].clone()), (json!(6), json!(20), json!("night-run")));
    let log = PathBuf::from(live["log"].as_str().unwrap());
    assert_eq!(l.log.as_deref(), Some(log.as_path()));
    assert!(log.file_name().unwrap().to_string_lossy().starts_with("ready-"), "{}", log.display());
    assert!(!log.file_name().unwrap().to_string_lossy().contains(':'), "a name Windows takes");
    let run = live["run"].as_str().unwrap().to_string();
    let rec: Value = serde_json::from_str(&std::fs::read_to_string(h.lab().join("runs").join(&run).join("run.json")).unwrap()).unwrap();
    assert_eq!((rec["step"].clone(), rec["state"].clone()), (json!("forge-plan"), json!("running")));
    assert_eq!(rec["settings"], json!({ "plan": "ready", "run": "night-run", "hours": 6, "dollars": 20, "gpus": ["A100 80GB"] }));
    let text = std::fs::read_to_string(h.lab().join("runs").join(&run).join("run.json")).unwrap();
    assert!(!text.contains(KEY));

    // While it runs: the tab shows it, and a second start is refused.
    std::fs::write(&log, "renting a card\ntoken: abcdefghijklmnopqrstuv\n").unwrap();
    let v = call(&h.brain, "GET", "/api/lab/forge", json!({}));
    assert_eq!(v.body["live"]["running"], true, "{}", v.body["live"]);
    assert_eq!(v.body["live"]["tail"], json!(["renting a card", "[hidden]"]));
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "ready", "hours": 6, "dollars": 20 }));
    assert_eq!(r.body["error"], "A Forge run is already going. One at a time.");

    // Stop: the Forge here ends, then only this run's card goes, by its pod id.
    std::fs::write(h.forge().join("out/forge/pod-token-night-run.json"), json!({ "pod": "podabc123", "token": "never-read", "price": 1.5, "started": 1 }).to_string()).unwrap();
    let r = call(&h.brain, "POST", "/api/lab/forge/stop", json!({}));
    assert_eq!((r.status, r.body.clone()), (200, json!({ "stopped": true, "pod": true })));
    assert_eq!(*h.procs.killed.lock().unwrap(), vec![4001]);
    let k = h.procs.ran.lock().unwrap()[0].clone();
    assert_eq!(k.args[1..], ["--kill".to_string(), "podabc123".to_string()]);
    assert_eq!(k.cwd, forge);
    assert_eq!(k.env.get("RUNPOD_API_KEY").map(String::as_str), Some(KEY));

    // Once it has ended, the next look closes its run record with its end and about what the card cost.
    let v = call(&h.brain, "GET", "/api/lab/forge", json!({}));
    assert_eq!(v.body["live"]["running"], false);
    let rec: Value = serde_json::from_str(&std::fs::read_to_string(h.lab().join("runs").join(&run).join("run.json")).unwrap()).unwrap();
    assert_eq!(rec["state"], "done");
    assert_eq!(rec["cost"]["perHour"], 1.5);
    assert_eq!(rec["cost"]["from"], "the pod record, about");
    assert!(rec["ended"].is_string());
}

#[test]
fn a_halted_run_s_card_is_ended_and_its_record_cleared() {
    let h = home("halted", json!({ "labForgeStart": true }), &[("RUNPOD_API_KEY", KEY)], 9);
    std::fs::create_dir_all(h.lab()).unwrap();
    std::fs::write(h.lab().join("forge-live.json"), json!({ "plan": "p", "pid": 0, "halted": true, "podLeft": "podleft1", "pod": "podleft1" }).to_string()).unwrap();
    let r = call(&h.brain, "POST", "/api/lab/forge/stop", json!({}));
    assert_eq!(r.body, json!({ "stopped": true, "pod": true }));
    assert!(h.procs.killed.lock().unwrap().is_empty(), "pid 0 is never killed: it would mean the whole group");
    assert_eq!(h.procs.ran.lock().unwrap()[0].args[2], "podleft1");
    assert_eq!(h.live(), json!({ "plan": "p", "pid": 0, "halted": false, "podLeft": "", "pod": "podleft1", "stopped": true }));
    // Importing: nothing was rented yet.
    std::fs::write(h.lab().join("forge-live.json"), json!({ "plan": "p", "pid": 77, "importing": true }).to_string()).unwrap();
    let r = call(&h.brain, "POST", "/api/lab/forge/stop", json!({}));
    assert_eq!(r.body, json!({ "stopped": true, "pod": false }));
    assert_eq!(*h.procs.killed.lock().unwrap(), vec![77]);
    assert_eq!(h.live(), json!({ "plan": "p", "pid": 0, "importing": false, "stopped": true }));
}

#[test]
fn lessons_from_hugging_face_come_in_before_the_run_starts() {
    let h = home("import", json!({ "labForgeStart": true }), &[("RUNPOD_API_KEY", KEY)], 9);
    std::fs::write(h.forge().join("import-lessons.mjs"), "// stand-in\n").unwrap();
    let mut p = ready_plan();
    p["hf_lessons"] = json!([{ "repo": "someone/lessons", "file": "a.jsonl" }]);
    h.plan("ready", p);
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "ready", "hours": 6, "dollars": 20 }));
    assert_eq!(r.body, json!({ "started": true, "importing": true }));
    wait_until(|| h.procs.launched.lock().unwrap().len() == 2 && h.live().get("pid") == Some(&json!(4002)));
    let list = h.procs.launched.lock().unwrap().clone();
    assert!(list[0].args[0].ends_with("import-lessons.mjs"));
    assert_eq!(list[0].env, h.brain.machine.env, "the importer gets Bob's own environment, nothing added");
    let run_plan = PathBuf::from(&list[0].args[2]);
    assert!(run_plan.to_string_lossy().ends_with(".plan.json"));
    assert_eq!(list[1].args[2], run_plan.to_string_lossy(), "the run reads the copy with the lessons brought in");
    assert!(h.live().get("importing").is_none());

    // An importer that fails: the run never starts and the record says why.
    let h = home("import-fails", json!({ "labForgeStart": true }), &[("RUNPOD_API_KEY", KEY)], 9);
    std::fs::write(h.forge().join("import-lessons.mjs"), "// stand-in\n").unwrap();
    *h.procs.importer.lock().unwrap() = Some((2, false));
    let mut p = ready_plan();
    p["hf_lessons"] = json!(["x"]);
    h.plan("ready", p);
    let r = call(&h.brain, "POST", "/api/lab/forge/start", json!({ "id": "ready", "hours": 6, "dollars": 20 }));
    assert_eq!(r.status, 200);
    wait_until(|| h.live().get("failed").is_some());
    let live = h.live();
    assert_eq!((live["pid"].clone(), live["importing"].clone()), (json!(0), json!(false)));
    assert_eq!(h.procs.launched.lock().unwrap().len(), 1);
    let log = std::fs::read_to_string(live["log"].as_str().unwrap()).unwrap();
    assert!(log.contains("(importer exit 2), so the run didn't start and nothing was rented."), "{log}");
}

// ---------------------------------------------------------------- Hugging Face

#[test]
fn hugging_face_cards_read_as_the_lab_reads_them() {
    let model = json!({
        "cardData": { "license": "apache-2.0" }, "gated": false,
        "safetensors": { "total": 30_532_122_624u64 }, "config": { "architectures": ["Qwen3MoeForCausalLM"], "model_type": "qwen3_moe" },
        "siblings": [{ "rfilename": "model-00001.safetensors" }, { "rfilename": "a.gguf" }, { "rfilename": "" }],
    });
    let set = json!({ "tags": ["license:cc-by-4.0", "x"], "siblings": [{ "rfilename": "train.jsonl" }, { "rfilename": "README.md" }] });
    let hf = fake_hf(vec![
        ("/api/models/Qwen/Qwen3-30B-A3B".into(), 200, String::new(), model.to_string()),
        ("/api/models/someone/gguf-only/revision/v1".into(), 200, String::new(), json!({ "siblings": [{ "rfilename": "b.gguf" }] }).to_string()),
        ("/api/datasets/someone/lessons".into(), 200, String::new(), set.to_string()),
        ("/api/models/someone/private".into(), 401, String::new(), "{}".into()),
        ("/api/models/someone/moved".into(), 302, "location: /elsewhere\r\n".into(), String::new()),
        ("/api/models/someone/odd".into(), 200, String::new(), "not json".into()),
        ("/api/models/someone/busy".into(), 503, String::new(), "{}".into()),
    ]);
    let h = home("hf", json!({}), &[], hf.port);
    let ask = |r: &str, kind: Option<&str>| {
        let mut b = json!({ "ref": r });
        if let Some(k) = kind {
            b["kind"] = json!(k);
        }
        call(&h.brain, "POST", "/api/lab/forge/hf", b)
    };
    let r = ask("https://huggingface.co/Qwen/Qwen3-30B-A3B", None);
    assert_eq!(r.status, 200);
    assert_eq!(r.body, json!({
        "ok": true, "kind": "model", "repo": "Qwen/Qwen3-30B-A3B", "revision": "", "file": "", "license": "apache-2.0", "licenseKnown": true,
        "licenseOpen": true, "gated": false, "private": false, "url": "https://huggingface.co/Qwen/Qwen3-30B-A3B", "paramsB": 30.5, "cls": r.body["cls"],
        "moe": true, "arch": "Qwen3MoeForCausalLM", "weights": true, "gguf": ["a.gguf"],
    }));
    assert!(hf.asked.lock().unwrap()[0].1.is_none(), "no token, no header");
    let r = ask("hf:someone/gguf-only@v1", None);
    assert_eq!((r.body["weights"].clone(), r.body["paramsB"].clone(), r.body["license"].clone(), r.body["licenseKnown"].clone()), (json!(false), Value::Null, json!(""), json!(false)));
    assert!(r.body["warn"].as_str().unwrap().starts_with("This repo has no safetensors weights"));
    assert!(r.body["note"].as_str().unwrap().starts_with("No licence on its card"));
    let r = ask("someone/lessons", Some("dataset"));
    assert_eq!((r.body["kind"].clone(), r.body["files"].clone(), r.body["license"].clone()), (json!("dataset"), json!(["train.jsonl"]), json!("cc-by-4.0")));
    assert_eq!(r.body["url"], "https://huggingface.co/datasets/someone/lessons");
    let r = ask("hf:datasets/someone/lessons:missing.jsonl", None);
    assert_eq!(r.body, json!({ "ok": false, "error": "someone/lessons has no file called missing.jsonl." }));
    assert_eq!(ask("someone/private", None).body["error"], "This one is private or gated. Put your own HF_TOKEN in your environment, accept its terms on its page, and look again.");
    assert_eq!(ask("someone/moved", None).body["error"], "Hugging Face couldn't be reached from this replicant matrix.", "a redirect is refused");
    assert_eq!(ask("someone/odd", None).body["error"], "Hugging Face sent something the Lab couldn't read.");
    assert_eq!(ask("someone/busy", None).body["error"], "Hugging Face answered 503. Try again later.");
    assert_eq!(ask("someone/none", None).body["error"], "Hugging Face has no model called someone/none.");
    assert_eq!(ask("not a name", None).body["error"], "That isn't a Hugging Face name or link. It looks like owner/name, or a huggingface.co link.");

    // A token goes only to Hugging Face, in a header.
    let h = home("hf-token", json!({}), &[("HF_TOKEN", HF)], hf.port);
    let r = call(&h.brain, "POST", "/api/lab/forge/hf", json!({ "ref": "someone/private" }));
    assert_eq!(r.body["error"], "Hugging Face says your token can't open this one. If it's gated, accept its terms on its page first.");
    assert!(!r.body.to_string().contains(HF));
    let last = hf.asked.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.1.as_deref(), Some(format!("Bearer {HF}").as_str()));
}

#[test]
fn nothing_answers_another_device() {
    let h = home("remote", json!({}), &[], 9);
    for p in ["/api/lab/forge/start", "/api/lab/forge/stop", "/api/lab/forge/hf"] {
        let mut c = Call::post(p, json!({}));
        c.local = false;
        let r = (find(&["forge-run".to_string()], "POST", p).unwrap().handle)(&h.brain, &c);
        assert_eq!(r.status, 403, "{p}");
    }
}

// ---------------------------------------------------------------- the real process calls

fn stand_in_saying(dir: &Path, code: i32, out: &str) -> String {
    let mut b = std::fs::read(env!("CARGO_BIN_EXE_stand-in")).unwrap();
    b.extend_from_slice(format!("\0stand-in\0{code}\n{out}").as_bytes());
    let f = dir.join(if cfg!(windows) { "said.exe" } else { "said" });
    std::fs::write(&f, b).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    f.to_string_lossy().into_owned()
}

#[test]
fn a_launched_program_logs_ends_and_is_reaped() {
    let dir = std::env::temp_dir().join(format!("ls-procs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _gone = Gone(dir.clone());
    let exe = stand_in_saying(&dir, 3, "forge says hello\n");
    let log = dir.join("run.log");
    std::fs::write(&log, "before\n").unwrap();
    let l = Launch { exe: exe.clone(), args: vec!["--plan".into(), "x".into()], cwd: dir.clone(), env: Default::default(), input: Some(b"yes\n".to_vec()), log: Some(log.clone()), detached: true };
    let (tx, rx) = std::sync::mpsc::channel();
    let pid = lightsmith_brain::procs::launch(&l, Box::new(move |c| tx.send(c).unwrap())).unwrap();
    assert!(pid > 0);
    assert_eq!(rx.recv_timeout(Duration::from_secs(30)).unwrap(), Some(3));
    assert!(!lightsmith_brain::procs::alive(pid), "an ended program is reaped, never left answering alive");
    assert_eq!(std::fs::read_to_string(&log).unwrap().replace("\r\n", "\n"), "before\nforge says hello\n", "its output is added to the log");
    let (code, out) = lightsmith_brain::procs::run_in(&Launch { log: None, input: None, detached: false, ..l.clone() }, None);
    assert_eq!((code, out.replace("\r\n", "\n")), (3, "forge says hello\n".to_string()));
    let missing = Launch { exe: dir.join("no-such-program").to_string_lossy().into_owned(), ..l };
    assert!(lightsmith_brain::procs::launch(&missing, Box::new(|_| {})).unwrap_err().ends_with("ENOENT"));
}
