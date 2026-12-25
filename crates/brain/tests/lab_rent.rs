//! Rented jobs (src/lab_rent.rs, src/lab_rent_run.rs), whole runs over the real routes. RunPod, Hugging Face and the
//! rented GPU are stand-ins in this file: nothing here reaches a real one, rents or spends anything, and the keys are
//! made up.

use lightsmith_brain::agent::live::{Desk, FixedLink, Setup};
use lightsmith_brain::agent::stream::Wait;
use lightsmith_brain::agent::{Can, Env, Os};
use lightsmith_brain::lab_rent_run::{pick_up, Pace};
use lightsmith_brain::outside::{Cut, Fetch, Opened};
use lightsmith_brain::{config, hash, Brain, Call, Home, Machine};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RP: &str = "made-up-runpod-key-000";
const HF: &str = "hf_madeupkey000111222";
const API: &str = "https://api.runpod.io/v2";

/// The stand-in services and the GPU.
struct World {
    /// Every request: method, address, headers, body.
    asked: Vec<(String, String, String, Vec<u8>)>,
    pods: Vec<Value>,
    made: usize,
    balance: f64,
    price: f64,
    /// Files on Hugging Face: repo, name, size.
    hub: Vec<(String, String, f64)>,
    stamp: String,
    role: &'static str,
    config: Value,
    /// The GPU: its status, whether its script ended, its ready files, and what it was sent.
    status: Value,
    ended: bool,
    ready: Vec<(String, Vec<u8>)>,
    put: Vec<(String, Vec<u8>)>,
    picks: Vec<String>,
    /// Sends only this many bytes of a file in one answer.
    breaks: Option<usize>,
    lose_create: bool,
    /// How many times RunPod's list leaves a new pod out.
    late: usize,
    stuck: bool,
    no_delete: bool,
    /// What the job says after the next look at it, when it ends right behind that look.
    then: Option<Value>,
}

type Shared = Arc<Mutex<World>>;
struct Web(Shared);

fn reply(status: u16, body: impl Into<Vec<u8>>) -> Result<Opened, String> {
    Ok(Opened { status, headers: vec![], body: Box::new(std::io::Cursor::new(body.into())) })
}

impl Fetch for Web {
    fn open(&self, _m: &str, url: &str, h: &[(String, String)], _c: &Arc<Cut>) -> Result<Opened, String> {
        let w = self.0.lock().unwrap();
        let path = url.strip_prefix("https://huggingface.co").expect("only Hugging Face is read this way");
        assert!(h.iter().all(|x| x.1 == format!("Bearer {HF}")));
        if path == "/api/whoami-v2" {
            return reply(200, json!({ "name": "me", "auth": { "accessToken": { "role": w.role } } }).to_string());
        }
        if path.contains("/upload-check.txt") {
            return reply(200, w.stamp.clone());
        }
        if path.ends_with("/config.json") {
            return reply(200, w.config.to_string());
        }
        let repo = path.strip_prefix("/api/models/").and_then(|p| p.split("/revision/").next()).unwrap_or("");
        let files: Vec<Value> = w.hub.iter().filter(|f| f.0 == repo).map(|f| json!({ "rfilename": f.1, "size": f.2 })).collect();
        if files.is_empty() { reply(404, "") } else { reply(200, json!({ "siblings": files, "gated": false }).to_string()) }
    }

    fn send_web(&self, m: &str, url: &str, headers: &[(String, String)], body: &[u8], _c: &Arc<Cut>) -> Result<Opened, String> {
        let mut w = self.0.lock().unwrap();
        let header = |n: &str| headers.iter().find(|h| h.0.eq_ignore_ascii_case(n)).map(|h| h.1.clone()).unwrap_or_default();
        w.asked.push((m.into(), url.into(), format!("{headers:?}"), body.to_vec()));
        if url.starts_with("https://huggingface.co/") {
            assert_eq!(header("Authorization"), format!("Bearer {HF}"));
            if url.contains("/commit/main") {
                let line: Value = serde_json::from_str(std::str::from_utf8(body).unwrap().lines().nth(1).unwrap()).unwrap();
                w.stamp = String::from_utf8(from_base64(line["value"]["content"].as_str().unwrap())).unwrap();
            }
            return reply(200, "{}");
        }
        if url == "https://api.runpod.io/graphql" {
            return reply(200, json!({ "data": { "gpuTypes": [{ "id": "NVIDIA L40S", "securePrice": w.price }], "myself": { "clientBalance": w.balance } } }).to_string());
        }
        if let Some(p) = url.strip_prefix(API) {
            assert_eq!(header("Authorization"), format!("Bearer {RP}"));
            return match (m, p) {
                ("DELETE", "/pods/zzzznotapod000") => reply(if w.no_delete { 403 } else { 404 }, ""),
                ("DELETE", _) if w.stuck => reply(500, format!("try later {RP}")),
                ("DELETE", _) => {
                    w.pods.retain(|x| p != format!("/pods/{}", x["id"].as_str().unwrap()));
                    reply(200, "")
                }
                ("GET", "/pods") if w.late > 0 => {
                    w.late -= 1;
                    reply(200, json!({ "pods": [] }).to_string())
                }
                ("GET", "/pods") => reply(200, json!({ "pods": w.pods }).to_string()),
                ("POST", "/pods") => {
                    let b: Value = serde_json::from_slice(body).unwrap();
                    if b["gpu"]["id"] != "NVIDIA L40S" {
                        return reply(500, "none free");
                    }
                    w.made += 1;
                    let pod = json!({ "id": format!("pod{:05}", w.made), "name": b["name"], "cost": w.price, "env": b["env"] });
                    w.pods.push(pod.clone());
                    if w.lose_create { Err("reset".into()) } else { reply(201, pod.to_string()) }
                }
                _ => panic!("{m} {url}"),
            };
        }
        // The GPU itself, which answers only while it is up.
        let rest = url.strip_prefix("https://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        let Some(pod) = w.pods.iter().find(|p| host.starts_with(&format!("{}-", p["id"].as_str().unwrap()))).cloned() else { return reply(404, "") };
        if host.contains("-8766.") {
            assert_eq!(header("Authorization"), format!("Bearer {}", pod["env"]["CHAT_KEY"].as_str().unwrap()));
            let t = format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "delta": { "content": "Hello there." } }] }), json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }], "timings": { "predicted_per_second": 61.27 } }));
            return reply(200, t);
        }
        let mine = || assert_eq!(header("X-Pick-Secret"), pod["env"]["PICK_SECRET"].as_str().unwrap());
        match path {
            "out/status.json" if w.status.is_null() => reply(404, ""),
            "out/status.json" => {
                let said = w.status.to_string();
                if let Some(next) = w.then.take() {
                    w.status = next;
                    w.ended = true;
                }
                reply(200, said)
            }
            "out/job.log" => reply(200, "the GPU's log"),
            "out.done" if w.ended => reply(200, "x"),
            "pick" => {
                mine();
                let p = String::from_utf8(body.to_vec()).unwrap();
                match p.as_str() {
                    "download" => w.status["phase"] = json!("sending"),
                    "done" => {
                        w.status["phase"] = json!("done");
                        w.ended = true;
                    }
                    _ => {}
                }
                w.picks.push(p);
                reply(200, "ok")
            }
            p if p.starts_with("put/") => {
                mine();
                w.put.push((p[4..].into(), body.to_vec()));
                reply(200, "ok")
            }
            p if p.starts_with("files/") => {
                mine();
                let all = w.ready.iter().find(|f| f.0 == p[6..]).unwrap().1.clone();
                let from = header("Range").trim_start_matches("bytes=").trim_end_matches('-').parse::<usize>().unwrap_or(0);
                let part = &all[from..];
                reply(if from > 0 { 206 } else { 200 }, part[..part.len().min(w.breaks.unwrap_or(part.len()))].to_vec())
            }
            _ => reply(404, ""),
        }
    }
}

fn from_base64(s: &str) -> Vec<u8> {
    let abc = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits: Vec<u32> = s.bytes().filter(|c| *c != b'=').map(|c| abc.iter().position(|x| *x == c).unwrap() as u32).collect();
    bits.chunks(4).flat_map(|c| { let n = c.iter().fold(0, |a, b| a << 6 | b) << (6 * (4 - c.len())); (0..c.len() - 1).map(move |i| (n >> (16 - 8 * i)) as u8) }).collect()
}

struct Rig {
    root: PathBuf,
    brain: Brain,
    world: Shared,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn brain(root: &std::path::Path, world: &Shared) -> Brain {
    let home_dir = root.join("home");
    let file = root.join("config.json");
    let cfg: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let home = Home::new(file, Some(home_dir.clone()), &cfg);
    let mut machine = Machine { home_dir: home_dir.clone(), ..Machine::test() };
    machine.env.insert("RUNPOD_API_KEY".into(), RP.into());
    machine.env.insert("HF_TOKEN".into(), HF.into());
    let (h, m, hd) = (home.clone(), machine.clone(), home_dir.display().to_string());
    let desk = Desk::new(Setup {
        env: Box::new(move || Ok(Env { cfg: config::load(&h, &m), home: h.clone(), os: Os::Linux, home_dir: hd.clone(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: Some(m.clone()) })),
        link: Arc::new(FixedLink { port: 1, wait: Wait::default() }),
        now: Box::new(|| 1_700_000_000_000),
        zone: "UTC".into(),
        sessions: home.data_dir.join("sessions"),
    });
    let mut brain = Brain::with_machine(home, machine);
    brain.fetch = Arc::new(Web(world.clone()));
    brain.lab.rents().set_pace(Pace { look: Duration::from_millis(10), again: Duration::from_millis(1) });
    brain.lab.rents().set_room(50 << 30);
    let _ = brain.agent.set(desk);
    brain
}

fn rig(tag: &str) -> Rig {
    let root = std::env::temp_dir().join(format!("ls-lab-rent-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), json!({ "engine": "llamacpp", "labForgeStart": true }).to_string()).unwrap();
    let hub = [("big/Moe", "model-1.safetensors", 4e9), ("big/Moe", "config.json", 900.0), ("run/Moe-GGUF", "Moe-Q4_K_M.gguf", 20e9), ("run/Moe-GGUF", "mmproj-x.gguf", 1e9)];
    let world = Arc::new(Mutex::new(World {
        asked: vec![], pods: vec![], made: 0, balance: 100.0, price: 1.0, hub: hub.map(|x| (x.0.into(), x.1.into(), x.2)).to_vec(), stamp: String::new(), role: "write", config: json!({ "text_config": { "num_experts": 128 } }),
        status: Value::Null, ended: false, ready: vec![], put: vec![], picks: vec![], breaks: None, lose_create: false, late: 0, stuck: false, no_delete: false, then: None,
    }));
    Rig { brain: brain(&root, &world), root, world }
}

impl Rig {
    fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let on: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
        let c = if method == "GET" { Call::get(path) } else { Call::post(path, body) };
        let r = (lightsmith_brain::find(&on, method, path).unwrap().handle)(&self.brain, &c);
        (r.status, r.body)
    }
    fn post(&self, what: &str, body: Value) -> (u16, Value) {
        self.ask("POST", &format!("/api/lab/rent/{what}"), body)
    }
    fn start(&self, job: Value) -> String {
        let (s, v) = self.post("start", json!({ "job": job }));
        assert_eq!(s, 200, "{v}");
        v["started"].as_str().unwrap().into()
    }
    fn job(&self, id: &str) -> Value {
        let (_, v) = self.ask("GET", "/api/lab/rent", Value::Null);
        v["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id).cloned().unwrap_or(Value::Null)
    }
    fn until(&self, id: &str, what: &str, ok: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            let j = self.job(id);
            if ok(&j) {
                return j;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never {what}: {:#}", self.job(id));
    }
    fn ended(&self, id: &str) -> Value {
        self.until(id, "ended", |j| j["running"] == false)
    }
    fn status(&self, v: Value) {
        self.world.lock().unwrap().status = v;
    }
    fn pods(&self) -> usize {
        self.world.lock().unwrap().pods.len()
    }
    /// No key and no secret is in any file the Lab wrote, but the job's own .key while it runs.
    fn no_keys_written(&self) {
        let mut dirs = vec![self.root.join("home")];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() {
                    dirs.push(e.path());
                } else {
                    let t = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
                    assert!(!t.contains(RP) && !t.contains(HF), "a key is in {:?}", e.path());
                    assert!(!e.path().to_string_lossy().ends_with(".key"), "{:?} was left", e.path());
                }
            }
        }
    }
}

fn quants() -> Value {
    json!({ "kind": "quants", "name": "Moe", "source": { "repo": "big/Moe" }, "upload": { "repo": "me/Moe-GGUF" }, "levels": ["Q4_K_M"], "cards": ["NVIDIA RTX A5000", "NVIDIA L40S"], "cap_usd": 20 })
}
fn chat() -> Value {
    json!({ "kind": "chat", "source": { "repo": "run/Moe-GGUF", "file": "Moe-Q4_K_M.gguf" }, "cards": ["NVIDIA RTX A5000", "NVIDIA L40S"], "cap_usd": 5 })
}

#[test]
fn a_job_that_ends_between_two_questions_is_done_not_failed() {
    let r = rig("between");
    r.status(json!({ "phase": "setup", "step": "Getting ready", "at": 1 }));
    {
        let mut w = r.world.lock().unwrap();
        w.hub.push(("me/Moe-GGUF".into(), "Moe-Q4_K_M.gguf".into(), 1234.0));
        w.then = Some(json!({ "phase": "done", "step": "Done", "files": [{ "name": "Moe-Q4_K_M.gguf", "bytes": 1234 }], "at": 2 }));
    }
    let id = r.start(quants());
    let j = r.ended(&id);
    assert_eq!((&j["live"]["state"], &j["live"]["step"]), (&json!("done"), &json!("Done: every file is on Hugging Face. The GPU is deleted.")), "{j:#}");
    assert_eq!(r.pods(), 0);
}

#[test]
fn smaller_files_go_up_and_the_gpu_is_deleted() {
    let r = rig("quants");
    r.status(json!({ "phase": "setup", "step": "Getting ready", "at": 1 }));
    let id = r.start(quants());
    let j = r.until(&id, "running", |j| j["live"]["step"] == "Getting ready");
    assert_eq!((r.pods(), &j["live"]["state"]), (1, &json!("running")));
    let (s, v) = r.post("start", json!({ "job": quants() }));
    assert!(s == 400 && v["error"].as_str().unwrap().contains("One at a time"), "{v}");
    let (s, v) = r.post("forget", json!({ "id": id }));
    assert_eq!((s, &v["error"]), (400, &json!("Stop it first.")));
    {
        let mut w = r.world.lock().unwrap();
        w.hub.push(("me/Moe-GGUF".into(), "Moe-Q4_K_M.gguf".into(), 1234.0));
        w.status = json!({ "phase": "done", "step": "Done", "files": [{ "name": "Moe-Q4_K_M.gguf", "bytes": 1234 }], "at": 2 });
        w.ended = true;
    }
    let j = r.ended(&id);
    assert_eq!((&j["live"]["state"], &j["live"]["step"]), (&json!("done"), &json!("Done: every file is on Hugging Face. The GPU is deleted.")), "{j:#}");
    assert_eq!(r.pods(), 0);
    r.no_keys_written();
    let w = r.world.lock().unwrap();
    // The A5000 had none free, so the next GPU was asked for. The Hugging Face key goes to the pod, RunPod's never does.
    let made: Vec<&Vec<u8>> = w.asked.iter().filter(|a| a.0 == "POST" && a.1 == format!("{API}/pods")).map(|a| &a.3).collect();
    let body = String::from_utf8(made[1].clone()).unwrap();
    assert!(made.len() == 2 && body.contains(HF) && !body.contains(RP) && body.contains("lightsmith-lab-moe-"));
    drop(w);
    let ledger = std::fs::read_to_string(r.root.join("home/inn/bob/rentals-ledger.json")).unwrap();
    assert!(ledger.contains("Lab: Moe") && ledger.contains("pod00001"), "{ledger}");
    assert_eq!(r.post("forget", json!({ "id": id })).0, 200);
    assert!(r.job(&id).is_null());
}

#[test]
fn a_cut_waits_for_the_pick_and_comes_home_whole() {
    let r = rig("cut");
    let data: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
    let file = json!({ "name": "Moe-64e-Q4_K_M.gguf", "bytes": data.len(), "sha256": hash::sha256_hex(&data) });
    let keep = r.root.join("keep.json");
    std::fs::write(&keep, json!({ "layers": [[0, 1]] }).to_string()).unwrap();
    {
        let mut w = r.world.lock().unwrap();
        w.ready = vec![("Moe-64e-Q4_K_M.gguf".into(), data.clone())];
        w.breaks = Some(20_000);
        w.status = json!({ "phase": "waiting", "step": "Ready", "ready": [file], "can_upload": "no", "at": 1 });
    }
    let job = json!({ "kind": "cut", "name": "Moe-64e", "source": { "repo": "big/Moe" }, "levels": ["Q4_K_M"], "cards": ["NVIDIA L40S"], "cap_usd": 20, "cut": { "count_on": "file" } });
    let (s, v) = r.post("start", json!({ "job": job, "keepFile": "/nowhere.json" }));
    assert!(s == 400 && v["error"].as_str().unwrap().contains("keep file"), "{v}");
    let (s, v) = r.post("start", json!({ "job": job, "keepFile": keep }));
    assert_eq!(s, 200, "{v}");
    let id = v["started"].as_str().unwrap();
    r.until(id, "waiting", |j| j["live"]["phase"] == "waiting" && j["live"]["sentInputs"] == true);
    assert_eq!(r.post("pick", json!({ "id": id, "pick": "upload" })).0, 400, "no Hugging Face name to upload to");
    r.brain.lab.rents().set_room(1000);
    let (s, v) = r.post("pick", json!({ "id": id, "pick": "download" }));
    assert!(s == 400 && v["error"].as_str().unwrap().contains("Make room"), "{v}");
    r.brain.lab.rents().set_room(50 << 30);
    assert_eq!(r.post("pick", json!({ "id": id, "pick": "download" })).0, 200);
    let j = r.ended(id);
    assert_eq!(j["live"]["step"], "Done: the files are on this computer. The GPU is deleted.", "{j:#}");
    let path = j["live"]["downloaded"][0]["path"].as_str().unwrap().to_string();
    assert_eq!(std::fs::read(&path).unwrap(), data);
    let w = r.world.lock().unwrap();
    assert_eq!((w.put[0].0.as_str(), w.put[1].0.as_str(), w.picks.clone()), ("keep.json", "ready", vec!["download".to_string(), "done".into()]));
    assert_eq!(w.asked.iter().filter(|a| a.1.contains("/files/")).count(), 3, "it went on where it broke off");
    drop(w);
    let (s, v) = r.post("use", json!({ "id": id, "file": "Moe-64e-Q4_K_M.gguf" }));
    assert_eq!((s, &v["id"]), (200, &json!("lab-moe-64e-q4-k-m")), "{v}");
    assert!(std::fs::read_to_string(r.root.join("home/inn/bob/lab/made.json")).unwrap().contains("Moe-64e-Q4_K_M"));
    r.no_keys_written();
}

#[test]
fn a_changed_file_is_refused_and_the_gpu_still_goes() {
    let r = rig("changed");
    {
        let mut w = r.world.lock().unwrap();
        w.ready = vec![("a.gguf".into(), b"other bytes".to_vec())];
        w.status = json!({ "phase": "waiting", "ready": [{ "name": "a.gguf", "bytes": 11, "sha256": hash::sha256_hex(b"right bytes") }], "can_upload": "no", "at": 1 });
    }
    let id = r.start(json!({ "kind": "cut", "name": "a", "source": { "repo": "big/Moe" }, "levels": ["Q4_K_M"], "cards": ["NVIDIA L40S"], "cap_usd": 20, "cut": { "keep": 64 } }));
    r.until(&id, "waiting", |j| j["live"]["phase"] == "waiting");
    assert_eq!(r.post("pick", json!({ "id": id, "pick": "download" })).0, 200);
    let j = r.ended(&id);
    assert!(j["live"]["state"] == "failed" && j["live"]["step"].as_str().unwrap().contains("different from the GPU's copy"), "{j:#}");
    assert_eq!(r.pods(), 0);
}

#[test]
fn a_chat_answers_saves_what_is_marked_and_stops() {
    let r = rig("chat");
    let id = r.start(chat());
    r.until(&id, "running", |j| j["live"]["state"] == "running");
    assert_eq!(r.post("chat", json!({ "id": id, "messages": [{ "role": "user", "content": "Hi" }] })).0, 400, "not ready yet");
    r.status(json!({ "phase": "ready", "step": "Ready to chat", "tps": "60.1", "on_card": "all layers", "at": 1 }));
    let j = r.until(&id, "ready", |j| j["live"]["chatReady"] == true);
    assert_eq!(j["live"]["tps"], json!(60.1));
    assert_eq!(j["job"]["cards"].as_array().unwrap().len(), 2);
    let (s, v) = r.post("chat", json!({ "id": id, "messages": [{ "role": "user", "content": "Hi" }] }));
    assert_eq!((s, &v), (200, &json!({ "text": "Hello there.", "tps": 61.3 })));
    let said = json!([{ "role": "user", "content": "Hi" }, { "role": "assistant", "content": "Hello there." }]);
    assert_eq!(r.post("mark", json!({ "id": id, "kind": "lesson", "messages": said })).1["count"], 1);
    assert_eq!(r.post("mark", json!({ "id": id, "kind": "lesson", "messages": said })).1["count"], 2);
    assert_eq!(r.post("mark", json!({ "id": id, "kind": "test", "messages": said })).1["saved"], "test");
    assert_eq!(r.post("mark", json!({ "id": id, "kind": "lesson", "messages": [said[0]] })).0, 400);
    assert_eq!(r.post("stop", json!({ "id": id })).0, 200);
    let j = r.ended(&id);
    assert_eq!((&j["live"]["state"], &j["live"]["step"], r.pods()), (&json!("stopped"), &json!("You stopped it. The GPU is deleted."), 0));
    assert_eq!(r.post("chat", json!({ "id": id, "messages": said })).0, 400);
    r.no_keys_written();
    let w = r.world.lock().unwrap();
    let made = w.asked.iter().filter(|a| a.0 == "POST" && a.1 == format!("{API}/pods")).count();
    assert_eq!(made, 1, "the 24 GB GPU can't hold it, so it was never asked for");
    let sent: Value = serde_json::from_slice(&w.asked.iter().find(|a| a.1.contains("-8766.")).unwrap().3).unwrap();
    assert_eq!(sent["chat_template_kwargs"], json!({ "enable_thinking": false }));
}

#[test]
fn what_is_wrong_is_said_and_nothing_is_rented() {
    let r = rig("check");
    let check = |job: Value| r.post("check", json!({ "job": job })).1;
    let v = check(quants());
    assert!(v["ok"] == true && v["est"]["usd"].as_f64().unwrap() > 0.0, "{v:#}");
    let v = check(chat());
    assert!(v["ok"] == true && v["files"].as_array().unwrap().len() == 1 && v["job"]["cards"] == json!(["NVIDIA L40S"]), "{v:#}");
    let has = |v: &Value, t: &str| assert!(v["ok"] == false && v["problems"].to_string().contains(t), "{t}: {v:#}");
    has(&check(json!({ "kind": "quants" })), "Pick the most to spend");
    let with = |k: &str, x: Value| { let mut j = quants(); *j.pointer_mut(k).unwrap() = x; j };
    has(&check(with("/source/repo", json!("run/Moe-GGUF"))), "no .safetensors files");
    has(&check(with("/source/repo", json!("no/Such"))), "no model called no/Such");
    has(&check(with("/cap_usd", json!(0.1))), "over your $0.1 limit");
    has(&check(with("/cap_usd", json!(95))), "$10 stays free");
    r.world.lock().unwrap().role = "read";
    has(&check(quants()), "can only read");
    r.world.lock().unwrap().role = "write";
    let mut cut = json!({ "kind": "cut", "name": "x", "source": { "repo": "big/Moe" }, "levels": ["Q4_K_M"], "cards": ["NVIDIA L40S"], "cap_usd": 20, "cut": { "keep": 128 } });
    has(&check(cut.clone()), "between 1 and 127");
    r.world.lock().unwrap().config = json!({});
    cut["cut"]["keep"] = json!(64);
    has(&check(cut), "isn't a mixture-of-experts model");
    // The checks run again on Rent, and a key that can't delete is found before anything is rented.
    let id = r.start(with("/cap_usd", json!(0.1)));
    assert_eq!(r.ended(&id)["live"]["state"], "refused");
    r.world.lock().unwrap().no_delete = true;
    let id = r.start(with("/name", json!("Two")));
    assert!(r.ended(&id)["live"]["problems"].to_string().contains("can't delete GPUs"));
    // The switch, and a month limit from Settings.
    std::fs::write(r.root.join("config.json"), json!({ "engine": "llamacpp", "rentals": { "caps": { "month": 5 } } }).to_string()).unwrap();
    let (s, v) = r.post("start", json!({ "job": quants() }));
    assert!(s == 400 && v["error"].as_str().unwrap().contains("Allow the Lab"), "{v}");
    has(&check(quants()), "this month's limit");
    assert_eq!(r.world.lock().unwrap().made, 0);
    r.no_keys_written();
}

#[test]
fn the_limit_ends_it_and_a_gpu_that_wont_go_is_said() {
    let r = rig("limit");
    r.status(json!({ "phase": "ready", "at": 1 }));
    let id = r.start(chat());
    r.until(&id, "running", |j| j["live"]["chatReady"] == true);
    r.world.lock().unwrap().stuck = true;
    // The hour's price as RunPod gave it is in the record: a job past its limit is stopped at the next look.
    let live = r.root.join("home/inn/bob/lab/rented-jobs").join(format!("{id}.live.json"));
    assert!(std::fs::read_to_string(&live).unwrap().contains("\"price\": 1"));
    assert_eq!(r.post("stop", json!({ "id": id })).0, 200);
    let j = r.ended(&id);
    assert!(j["lost"] == true && j["live"]["step"].as_str().unwrap().contains("could NOT be deleted"), "{j:#}");
    assert!(j["log"].to_string().contains("[key]") && !j["log"].to_string().contains(RP));
    assert_eq!((r.pods(), r.post("forget", json!({ "id": id })).0, r.post("start", json!({ "job": quants() })).0), (1, 400, 400));
    let (s, v) = r.post("stop", json!({ "id": id }));
    assert!(s == 400 && v["error"].as_str().unwrap().contains("couldn't be deleted"), "{v}");
    r.world.lock().unwrap().stuck = false;
    assert_eq!(r.post("stop", json!({ "id": id })).0, 200);
    assert_eq!((r.pods(), &r.job(&id)["lost"]), (0, &json!(false)));
    r.no_keys_written();

    // A dear GPU passes the limit at once.
    r.world.lock().unwrap().price = 4.0;
    let id = r.start(json!({ "kind": "chat", "name": "Dear", "source": chat()["source"], "cards": ["NVIDIA L40S"], "cap_usd": 5 }));
    r.until(&id, "running", |j| j["live"]["state"] == "running");
    r.post("stop", json!({ "id": id }));
    r.ended(&id);
    assert_eq!(r.pods(), 0);
}

#[test]
fn a_lost_answer_and_a_restart_lose_no_gpu() {
    let r = rig("lost");
    (r.world.lock().unwrap().lose_create, r.world.lock().unwrap().late) = (true, 2);
    r.status(json!({ "phase": "ready", "at": 1 }));
    let id = r.start(chat());
    r.until(&id, "found by its name", |j| j["live"]["chatReady"] == true);
    assert_eq!(r.pods(), 1);
    // The app closes: its record says running, the GPU goes on. A second copy opens on the same folder. What the first
    // one still does is kept off the record by copying the folder as it is.
    let again = std::env::temp_dir().join(format!("ls-lab-rent-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&again);
    let jobs = "home/inn/bob/lab/rented-jobs";
    std::fs::create_dir_all(again.join(jobs)).unwrap();
    std::fs::copy(r.root.join("config.json"), again.join("config.json")).unwrap();
    for end in [".json", ".live.json", ".key"] {
        std::fs::copy(r.root.join(jobs).join(format!("{id}{end}")), again.join(jobs).join(format!("{id}{end}"))).unwrap();
    }
    // Past its limit while the app was closed.
    let live = again.join(jobs).join(format!("{id}.live.json"));
    let mut l: Value = serde_json::from_str(&std::fs::read_to_string(&live).unwrap()).unwrap();
    l["startedAt"] = json!(l["startedAt"].as_f64().unwrap() - 6.0 * 3.6e6);
    std::fs::write(&live, l.to_string()).unwrap();
    // One of Bob's own jobs is left alone.
    std::fs::write(again.join(jobs).join("bobs.live.json"), json!({ "state": "running", "podId": "bobpod0001" }).to_string()).unwrap();
    let two = Rig { brain: brain(&again, &r.world), root: again, world: r.world.clone() };
    assert_eq!(two.job(&id)["lost"], true);
    pick_up(&two.brain);
    let j = two.ended(&id);
    assert!(j["live"]["step"].as_str().unwrap().contains("the $5 limit was reached") && j["live"]["podLeft"] == false, "{j:#}");
    assert_eq!(r.pods(), 0);
    assert!(!r.world.lock().unwrap().asked.iter().any(|a| a.1.contains("bobpod0001")));
    r.post("stop", json!({ "id": id }));
    r.ended(&id);
}
