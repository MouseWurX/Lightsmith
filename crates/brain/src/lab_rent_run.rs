// A rented job from the press on Rent to the GPU's deletion (Bob's rent-job.mjs go and killPod, and lab-rent.js's
// start, stop and chat). lab_rent.rs has the job, its checks and the money rules.
//
// Files, in <lab>/rented-jobs/: <id>.json (the job), <id>.live.json (where it is: what the page shows), <id>.log,
// <id>.key (the secret between this computer and the GPU, only while it runs), <id>.pick (Download, Upload or both),
// <id>.used (when a chat was last used), <id>-lessons.txt or <id>-keep.json (what a cut counts with), <id>-out/ (the
// GPU's own logs).
//
// The GPU answers on RunPod's https proxy: port 8765 for its status and files, 8766 for a chat.

use crate::agent::remote::{self, Extra, Remote, Style};
use crate::agent::request::{family_of, think_kwargs, think_top, Think};
use crate::agent::stream::Fail;
use crate::js::{self, get};
use crate::lab::lab_models_dir;
use crate::lab_cut::Signal;
use crate::lab_rent::{check, clean_job, going, hf_files, id_ok, jobs_dir, keys, live_of, month, pod_body, scrub, Keys, CALL, RUNPOD};
use crate::outside::{Cut, Fetch};
use crate::rental_run::{ask, hourly, list_of};
use crate::Brain;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Minutes without an answer from the GPU, and without anything new from it, before it is deleted.
const ANSWER_MIN: f64 = 25.0;
const STALE_MIN: f64 = 40.0;

/// How often to look; tests pass short ones.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// Between looks at the GPU.
    pub look: Duration,
    /// Before a failed delete or download is tried again.
    pub again: Duration,
}

/// The rented jobs watched here. One at a time.
#[derive(Default)]
pub struct Rents {
    on: Mutex<HashMap<String, Signal>>,
    pace: Mutex<Option<Pace>>,
    /// The free space tests say this computer has.
    room: Mutex<Option<u64>>,
}

impl Rents {
    fn on(&self) -> std::sync::MutexGuard<'_, HashMap<String, Signal>> {
        self.on.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn has(&self, id: &str) -> bool {
        self.on().contains_key(id)
    }
    pub fn set_pace(&self, p: Pace) {
        *self.pace.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
    }
    pub fn set_room(&self, bytes: u64) {
        *self.room.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes);
    }
    /// The free space where rented files land; None when it can't be read.
    pub(crate) fn room(&self, cfg: &Value) -> Option<u64> {
        let said = *self.room.lock().unwrap_or_else(|e| e.into_inner());
        said.or_else(|| lab_models_dir(cfg).ancestors().find(|d| d.is_dir()).and_then(crate::host::disk_free))
    }
    fn pace(&self) -> Pace {
        self.pace.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or(Pace { look: Duration::from_secs(30), again: Duration::from_secs(10) })
    }
    fn begin(&self, id: &str) -> Option<Signal> {
        let mut on = self.on();
        if !on.is_empty() {
            return None;
        }
        let s = Signal::default();
        on.insert(id.to_string(), s.clone());
        Some(s)
    }
}

/// Takes the job off the list when its thread ends, however it ends.
struct Off {
    b: Brain,
    id: String,
}

impl Drop for Off {
    fn drop(&mut self) {
        self.b.lab.rents().on().remove(&self.id);
        self.b.lab.broadcast(&self.b, json!({ "type": "lab-rent", "id": self.id, "ended": true }));
    }
}

// ---------------------------------------------------------------- RunPod

fn runpod(fetch: &dyn Fetch, method: &str, path: &str, body: Option<&Value>, k: &Keys) -> Result<(u16, String), String> {
    let headers = vec![("Content-Type".to_string(), "application/json".to_string()), ("Authorization".to_string(), format!("Bearer {}", k.runpod))];
    let sent = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
    ask(fetch, method, &format!("{RUNPOD}{path}"), &headers, &sent, CALL).map_err(|e| scrub(&e, k)).map(|(s, t)| (s, t))
}

/// Deletes a pod. One that isn't there any more is deleted.
fn delete(fetch: &dyn Fetch, pod: &str, k: &Keys) -> Result<(), String> {
    if !crate::forge_run::pod_ok(pod) {
        return Err("that isn't a RunPod id".into());
    }
    match runpod(fetch, "DELETE", &format!("/pods/{pod}"), None, k) {
        Ok((200..=299 | 404, _)) => Ok(()),
        Ok((s, t)) => Err(format!("RunPod answered {s} {}", scrub(&t, k))),
        Err(e) => Err(e),
    }
}

/// The pod with this name, if there is one: a create whose answer was lost may still have made it.
fn pod_named(fetch: &dyn Fetch, name: &str, k: &Keys) -> Result<Option<Value>, String> {
    let (s, t) = runpod(fetch, "GET", "/pods", None, k)?;
    if s != 200 {
        return Err(format!("RunPod answered {s} {}", scrub(&t, k)));
    }
    let j: Value = serde_json::from_str(&t).map_err(|_| "RunPod's list couldn't be read".to_string())?;
    Ok(list_of(&j, "pods").into_iter().find(|p| p["name"] == name).cloned())
}

// ---------------------------------------------------------------- one job

struct Job {
    b: Brain,
    cfg: Value,
    dir: PathBuf,
    id: String,
    stop: Signal,
    keys: Keys,
}

/// A download to this computer, on its own thread.
#[derive(Default)]
struct Down {
    bytes: AtomicU64,
    end: Mutex<Option<Result<Vec<Value>, String>>>,
}

impl Job {
    fn fetch(&self) -> &dyn Fetch {
        self.b.fetch.as_ref()
    }

    fn file(&self, end: &str) -> PathBuf {
        self.dir.join(format!("{}{end}", self.id))
    }

    fn say(&self, t: &str) {
        say(&self.dir, &self.id, &scrub(t, &self.keys));
    }

    fn live(&self, patch: Value) {
        set_live(&self.dir, &self.id, patch);
        self.b.lab.broadcast(&self.b, json!({ "type": "lab-rent", "id": self.id }));
    }

    /// Waits, and says whether Stop was pressed.
    fn wait(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while !self.stop.aborted() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50).min(d));
        }
        self.stop.aborted()
    }

    /// Checks again, rents one GPU and watches it to its end.
    fn go(&self, job: Value) {
        let fetch = self.fetch();
        let c = check(fetch, &job, &self.keys, month(&self.b, &self.cfg), js::now_ms());
        for s in c["steps"].as_array().into_iter().flatten() {
            self.say(&if s["ok"] == json!(true) { format!("ok  {}", js::string_or_empty(s.get("what"))) } else { format!("NO  {}", js::string_or_empty(s.get("why"))) });
        }
        if c["ok"] != json!(true) {
            self.live(json!({ "state": "refused", "step": "Not rented", "problems": c["problems"] }));
            return self.say("nothing was rented");
        }
        let job = c["job"].clone();
        // A key that can start a pod but not delete one would leave it billing: it is asked to delete one that can't exist.
        if let Ok((s @ (401 | 403), _)) = runpod(fetch, "DELETE", "/pods/zzzznotapod000", None, &self.keys) {
            let why = format!("This RunPod key can't delete GPUs ({s}), so one started with it could not be stopped. Nothing was rented. Make a key that can read and write pods.");
            self.live(json!({ "state": "refused", "step": "Not rented", "problems": [why] }));
            return self.say(&why);
        }
        if self.stop.aborted() {
            return self.live(json!({ "state": "stopped", "step": "You stopped it before anything was rented." }));
        }
        let secret: String = crate::agent::live::random_bytes(24).iter().map(|b| format!("{b:02x}")).collect();
        if let Err(e) = write_private(&self.file(".key"), &secret) {
            return self.live(json!({ "state": "refused", "step": "Not rented", "problems": [format!("The Lab's folder couldn't be written ({e}).")] }));
        }
        let name = format!("lightsmith-lab-{}", self.id).chars().take(60).collect::<String>();
        let price = js::number(c.get("price"));
        self.live(json!({ "state": "renting", "step": "Renting a GPU", "podName": name, "price": c["price"], "startedAt": js::num(js::now_ms().floor()) }));
        let mut why = vec![];
        let mut pod = None;
        for gpu in job["cards"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            self.say(&format!("renting one {gpu}, at most ${}", js::num_text(js::number(job.get("cap_usd")))));
            match runpod(fetch, "POST", "/pods", Some(&pod_body(&name, gpu, &job, &c["est"], price, &self.keys.hf, &secret)), &self.keys) {
                Ok((200..=299, t)) if serde_json::from_str::<Value>(&t).is_ok_and(|p| crate::forge_run::pod_ok(&js::string_or_empty(p.get("id")))) => {
                    pod = serde_json::from_str(&t).ok();
                    break;
                }
                Ok((s, t)) if !(200..300).contains(&s) => {
                    why.push(format!("{gpu}: RunPod answered {s} {}", scrub(&t, &self.keys)));
                    if [401, 402, 403, 413, 422].contains(&s) {
                        break;
                    }
                }
                // No answer, or one without an id: the pod may be there all the same.
                _ => {
                    self.say("RunPod's answer was lost; looking for the GPU by its name");
                    return self.find_and_watch(job, &name);
                }
            }
        }
        match pod {
            Some(p) => self.rented(job, &p),
            None => {
                self.drop_key();
                self.say(&format!("no GPU was rented: {}", why.join(" | ")));
                self.live(json!({ "state": "refused", "step": "No GPU was free", "problems": why }));
            }
        }
    }

    /// Looks for the pod by its name until RunPod answers, then watches it, or says nothing was rented. It must be missing
    /// three times: a pod just made can take a moment to be listed.
    fn find_and_watch(&self, job: Value, name: &str) {
        let mut missing = 0;
        loop {
            match pod_named(self.fetch(), name, &self.keys) {
                Ok(Some(p)) => return self.rented(job, &p),
                Ok(None) if missing < 2 => missing += 1,
                Ok(None) => {
                    self.drop_key();
                    self.say("no GPU with that name is running: nothing was rented");
                    return self.live(json!({ "state": "refused", "step": "Not rented", "problems": ["RunPod's answer was lost, and no GPU was started. Try again."] }));
                }
                Err(e) => {
                    self.say(&format!("RunPod couldn't be asked ({e}); trying again"));
                    self.live(json!({ "step": "Asking RunPod whether the GPU was started" }));
                }
            }
            if self.wait(self.b.lab.rents().pace().look) {
                self.say("stopped while RunPod wasn't answering");
                return self.live(json!({ "state": "failed", "podLeft": true, "step": format!("RunPod didn't answer, so it isn't known whether a GPU named {name} is running. Press Stop to ask again, or look on RunPod's website.") }));
            }
        }
    }

    fn rented(&self, job: Value, pod: &Value) {
        let id = js::string_or_empty(pod.get("id"));
        let mut patch = json!({ "state": "running", "podId": id, "cap": job["cap_usd"], "step": "Starting the GPU", "phase": "starting" });
        if let Some(p) = hourly(pod).filter(|p| *p > 0.0) {
            patch["price"] = js::num(p);
        }
        self.live(patch);
        let price = js::number(live_of(&self.dir, &self.id).get("price"));
        self.say(&format!("rented {id} at ${price:.2} an hour"));
        self.watch(job);
    }

    fn url(&self, pod: &str, p: &str) -> String {
        format!("https://{pod}-8765.proxy.runpod.net/{p}")
    }

    fn read(&self, pod: &str, p: &str) -> Option<String> {
        ask(self.fetch(), "GET", &self.url(pod, p), &[], &[], CALL).ok().filter(|r| r.0 == 200).map(|r| r.1)
    }

    fn drop_key(&self) {
        let _ = std::fs::remove_file(self.file(".key"));
    }

    /// Looks at the GPU until the job is over, then deletes it.
    fn watch(&self, job: Value) {
        let first = live_of(&self.dir, &self.id);
        let pod = js::string_or_empty(first.get("podId"));
        let (price, started, cap) = (js::number(first.get("price")), js::number(first.get("startedAt")), js::number(job.get("cap_usd")));
        let secret = std::fs::read_to_string(self.file(".key")).unwrap_or_default().trim().to_string();
        let kind = js::string_or_empty(job.get("kind"));
        let (cut, chat) = (kind == "cut", kind == "chat");
        let count_on = js::string_or_empty(job.pointer("/cut/count_on"));
        let pace = self.b.lab.rents().pace();
        let picked_up = js::now_ms();
        // A lesson set can be tens of MB, so sending has longer than a look does.
        let post = |p: &str, body: &[u8]| matches!(ask(self.fetch(), "POST", &self.url(&pod, p), &[("X-Pick-Secret".to_string(), secret.clone())], body, if body.len() > 1 << 20 { CALL * 5 } else { CALL }), Ok((200, _)));
        let mut sent = !cut || count_on == "general" || first["sentInputs"] == json!(true);
        let mut picked = js::string_or_empty(first.get("picked"));
        let mut down: Option<Arc<Down>> = None;
        let end_downloads = Signal::default();
        let (mut answered, mut changed, mut seen, mut ready_at) = (0.0, 0.0, String::new(), 0.0);
        let mut status = Value::Null;
        // (the state to record, why, whether the GPU ended by itself)
        let (state, why, tell) = loop {
            if self.wait(pace.look) {
                break ("stopped", "you stopped it".to_string(), "You stopped it".to_string());
            }
            let now = js::now_ms();
            let got = self.read(&pod, "out/status.json");
            if let Some(t) = &got {
                answered = now;
                if let Ok(s) = serde_json::from_str(t) {
                    status = s;
                }
                let mark = format!("{}|{}", js::string_or_empty(status.get("at")), self.read(&pod, "out.live.sha").unwrap_or_default());
                if mark != seen {
                    seen = mark;
                    changed = now;
                }
            }
            let done = got.is_some() && self.read(&pod, "out.done").is_some();
            // The job writes its last status before out.done. One that ended after the status was read above has said more.
            if done && status["phase"] != "done" {
                if let Some(s) = self.read(&pod, "out/status.json").and_then(|t| serde_json::from_str(&t).ok()) {
                    status = s;
                }
            }
            let mut phase = js::string_or_empty(status.get("phase"));
            // A cut: what to count the experts with goes to the GPU, then the user's pick.
            if !sent && got.is_some() {
                let (from, to) = if count_on == "lessons" { ("-lessons.txt", "put/lessons.txt") } else { ("-keep.json", "put/keep.json") };
                if let Ok(t) = std::fs::read(self.file(from)) {
                    if post(to, &t) && post("put/ready", b"ok") {
                        sent = true;
                        self.say("sent what to count the experts with");
                        self.live(json!({ "sentInputs": true }));
                    }
                }
            }
            if cut && phase == "waiting" && picked.is_empty() {
                let p = std::fs::read_to_string(self.file(".pick")).unwrap_or_default().trim().to_string();
                if ["download", "upload", "both"].contains(&p.as_str()) && post("pick", p.as_bytes()) {
                    self.say(&format!("picked: {p}"));
                    picked = p;
                }
            }
            if cut && phase == "sending" && down.is_none() && (picked == "download" || picked == "both") {
                let d = Arc::new(Down::default());
                down = Some(d.clone());
                let (me, pod, secret, list, stop) = (Job { b: self.b.twin(), cfg: self.cfg.clone(), dir: self.dir.clone(), id: self.id.clone(), stop: self.stop.clone(), keys: self.keys.clone() }, pod.clone(), secret.clone(), status["ready"].as_array().cloned().unwrap_or_default(), end_downloads.clone());
                let _ = std::thread::Builder::new().name("lab-rent-files".into()).spawn(move || {
                    let r = me.download(&pod, &secret, &list, &stop, &d.bytes);
                    match &r {
                        // The GPU waits for this word before it ends.
                        Ok(_) => {
                            for _ in 0..5 {
                                if matches!(ask(me.fetch(), "POST", &me.url(&pod, "pick"), &[("X-Pick-Secret".to_string(), secret.clone())], b"done", CALL), Ok((200, _))) {
                                    break;
                                }
                                std::thread::sleep(pace.again);
                            }
                        }
                        Err(e) => me.say(&format!("the download stopped: {e}")),
                    }
                    *d.end.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                });
            }
            let landed = down.as_ref().and_then(|d| d.end.lock().unwrap_or_else(|e| e.into_inner()).clone());
            let mut said = js::string_or_empty(status.get("why"));
            if let Some(Err(e)) = &landed {
                phase = "failed".into();
                said = format!("the download to this computer failed: {e}");
            }
            let cost = price * (now - started).max(0.0) / 3.6e6;
            let files = landed.as_ref().and_then(|r| r.as_ref().ok()).cloned();
            let mut live = json!({
                "state": "running", "step": if phase.is_empty() { json!("Starting the GPU") } else { status["step"].clone() }, "phase": if phase.is_empty() { "starting" } else { &phase }, "cost": js::num(js::round(cost * 100.0) / 100.0),
                "files": status["files"].as_array().cloned().unwrap_or_default(), "got": js::num(num(&status, "got_bytes")), "want": js::num(num(&status, "want_bytes")), "done": js::num(num(&status, "done")), "of": js::num(num(&status, "of")),
            });
            if chat {
                live["tps"] = js::num(num(&status, "tps"));
                live["onGpu"] = json!(js::string_or_empty(status.get("on_card")));
                live["chatReady"] = json!(phase == "ready");
            }
            if cut {
                live["ready"] = json!(status["ready"].as_array().cloned().unwrap_or_default());
                live["canUpload"] = json!(status["can_upload"] == "yes");
                live["waited"] = js::num(num(&status, "waiting_s"));
                live["picked"] = json!(picked);
                live["dlBytes"] = json!(down.as_ref().map_or(0, |d| d.bytes.load(Ordering::Relaxed)));
                live["dlOf"] = js::num(if down.is_some() { status["ready"].as_array().into_iter().flatten().map(|f| num(f, "bytes")).sum() } else { 0.0 });
                if let Some(f) = &files {
                    live["downloaded"] = json!(f);
                }
            }
            self.live(live);
            // What ends it.
            let quiet = |since: f64, min: f64| now - f64::max(since, picked_up) > min * 60e3;
            if cost >= cap {
                break ("failed", format!("the ${} limit was reached", js::num_text(cap)), "Stopped".into());
            }
            if phase == "done" && done && !(cut && (picked == "download" || picked == "both") && files.is_none()) {
                break ("done", "the job is done".into(), String::new());
            }
            if phase == "stopped" || phase == "failed" || (done && phase != "done") {
                if said.is_empty() {
                    let l = self.read(&pod, "out/safety.log").unwrap_or_default();
                    said = l.lines().rev().find_map(|x| x.split_once("STALL: ").map(|y| y.1.split("; packing").next().unwrap_or("").to_string())).unwrap_or_else(|| "the job ended early on the GPU".into());
                }
                break ("failed", said, "Stopped".into());
            }
            if chat && phase == "ready" {
                if ready_at == 0.0 {
                    ready_at = now;
                }
                let used = std::fs::read_to_string(self.file(".used")).ok().and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(0.0);
                let idle = js::number(job.get("idle_min"));
                if now - f64::max(ready_at, used) > idle * 60e3 {
                    break ("done", format!("no message for {} minutes", js::num_text(idle)), "Ended".into());
                }
            }
            if quiet(answered, ANSWER_MIN) {
                break ("failed", format!("the GPU did not answer for {ANSWER_MIN} minutes"), "Stopped".into());
            }
            if quiet(changed, STALE_MIN) {
                break ("failed", format!("nothing new came from the GPU for {STALE_MIN} minutes"), "Stopped".into());
            }
        };
        end_downloads.abort();
        // The GPU's own logs, while it is still there.
        let out = self.file("-out");
        let _ = std::fs::create_dir_all(&out);
        for f in ["status.json", "job.log", "safety.log", "progress.log", "keep.json"] {
            if let Some(t) = self.read(&pod, &format!("out/{f}")) {
                let _ = std::fs::write(out.join(f), t);
            }
        }
        // Files that should be on Hugging Face are looked for there at their sizes.
        let files = status["files"].as_array().cloned().unwrap_or_default();
        let repo = js::string_or_empty(job.pointer("/upload/repo"));
        let mut missing: Vec<String> = vec![];
        if state == "done" && !files.is_empty() {
            let there = hf_files(self.fetch(), &repo, "main", &self.keys.hf).map(|x| x.0).unwrap_or_default();
            missing = files.iter().filter(|f| !there.iter().any(|t| json!(t.0) == f["name"] && t.1 == file_bytes(f))).map(|f| js::string_or_empty(f.get("name"))).collect();
        }
        let gone = self.end(&pod, &why, price, started, &job);
        let landed = live_of(&self.dir, &self.id);
        let here = !landed["downloaded"].as_array().map_or(true, Vec::is_empty);
        let mut step = if state != "done" || !tell.is_empty() {
            format!("{tell}: {why}")
        } else if !missing.is_empty() {
            format!("Done, but {} not on Hugging Face at the right size", missing.join(", "))
        } else {
            match (files.is_empty(), here) {
                (false, true) => "Done: the files are on Hugging Face and on this computer".into(),
                (false, false) => "Done: every file is on Hugging Face".into(),
                (true, true) => "Done: the files are on this computer".into(),
                _ => "Done".to_string(),
            }
        };
        if state == "stopped" {
            step = "You stopped it".into();
        }
        step += if gone { ". The GPU is deleted." } else { ". The GPU could NOT be deleted: press Stop to try again, or delete it on RunPod's website now." };
        self.live(json!({ "state": if missing.is_empty() { state } else { "failed" }, "step": step, "why": why, "chatReady": false, "missing": missing, "repo": repo, "podLeft": !gone }));
    }

    /// Deletes the GPU, asked up to six times, and writes down what it cost.
    fn end(&self, pod: &str, why: &str, price: f64, started: f64, job: &Value) -> bool {
        self.say(&format!("deleting the GPU ({why})"));
        let mut gone = false;
        for n in 0..6 {
            match delete(self.fetch(), pod, &self.keys) {
                Ok(()) => {
                    gone = true;
                    self.say("the GPU is deleted");
                    break;
                }
                Err(e) => self.say(&format!("deleting failed ({e})")),
            }
            if n < 5 {
                std::thread::sleep(self.b.lab.rents().pace().again);
            }
        }
        if gone {
            self.drop_key();
        } else {
            self.say(&format!("COULD NOT DELETE {pod}: delete it on RunPod's website now"));
        }
        let now = js::now_ms();
        let usd = price * (now - started).max(0.0) / 3.6e6;
        let d = self.b.desk();
        d.rentals().note(d, json!({ "rental": "lab", "name": format!("Lab: {}", js::string_or_empty(job.get("name"))), "service": "runpod", "model": job.pointer("/source/repo"), "minutes": js::num(js::round((now - started) / 60e3)), "usd": js::num(js::round(usd * 10000.0) / 10000.0), "machine": pod }));
        gone
    }

    /// Every ready file to this computer: a broken download goes on where it was, then the file must match the GPU's
    /// checksum.
    fn download(&self, pod: &str, secret: &str, list: &[Value], stop: &Signal, bytes: &AtomicU64) -> Result<Vec<Value>, String> {
        let dir = lab_models_dir(&self.cfg).join("rented").join(&self.id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let again = self.b.lab.rents().pace().again;
        let mut got = vec![];
        for f in list {
            let name = js::string_or_empty(f.get("name"));
            // The name comes from the GPU: only a plain file name is written.
            if name.is_empty() || name.starts_with('.') || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) {
                return Err("the GPU named a file in a way that isn't safe to write".into());
            }
            let (size, to, part) = (file_bytes(f) as u64, dir.join(&name), dir.join(format!("{name}.part")));
            let have = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let same = |p: &Path| crate::lab_run::sha256_file(p, stop).map(|h| json!(h) == f["sha256"]);
            if have(&to) == size && same(&to)? {
                bytes.fetch_add(size, Ordering::Relaxed);
            } else {
                bytes.fetch_add(have(&part).min(size), Ordering::Relaxed);
                let mut tries = 0;
                while have(&part) < size {
                    self.piece(&self.url(pod, &format!("files/{name}")), secret, &part, have(&part), stop, bytes)?;
                    if stop.aborted() {
                        return Err("it was stopped".into());
                    }
                    if have(&part) < size {
                        tries += 1;
                        if tries > 20 {
                            return Err(format!("{name} broke off 20 times"));
                        }
                        self.say(&format!("{name}: the download broke off at {} MB; going on from there", have(&part) / 1_000_000));
                        std::thread::sleep(again);
                    }
                }
                if have(&part) != size || !same(&part)? {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{name} arrived different from the GPU's copy"));
                }
                std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
            }
            self.say(&format!("{name} is on this computer and matches"));
            got.push(json!({ "name": name, "bytes": f["bytes"], "sha256": f["sha256"], "path": js::ps(&to) }));
        }
        Ok(got)
    }

    /// One request for the rest of a file, cut when nothing comes for a minute. Err only when this computer can't write.
    fn piece(&self, url: &str, secret: &str, part: &Path, from: u64, stop: &Signal, bytes: &AtomicU64) -> Result<(), String> {
        let mut headers = vec![("X-Pick-Secret".to_string(), secret.to_string())];
        if from > 0 {
            headers.push(("Range".into(), format!("bytes={from}-")));
        }
        let cut = Cut::new();
        let moved = Arc::new(Mutex::new((Instant::now(), false)));
        let (c, m, s) = (cut.clone(), moved.clone(), stop.clone());
        let _ = std::thread::Builder::new().name("lab-rent-guard".into()).spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            let (last, over) = *m.lock().unwrap_or_else(|e| e.into_inner());
            if over {
                return;
            }
            if s.aborted() || last.elapsed() > Duration::from_secs(60) {
                return c.cut();
            }
        });
        let r = (|| {
            let Ok(mut o) = self.fetch().send_web("GET", url, &headers, &[], &cut) else { return Ok(()) };
            if o.status != 200 && o.status != 206 {
                return Ok(());
            }
            // A server that starts over sends the whole file again.
            let fresh = o.status == 200;
            if fresh && from > 0 {
                bytes.fetch_sub(from.min(bytes.load(Ordering::Relaxed)), Ordering::Relaxed);
            }
            let mut file = std::fs::OpenOptions::new().create(true).write(true).append(!fresh).truncate(fresh).open(part).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 1 << 20];
            while let Ok(n) = o.body.read(&mut buf) {
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n]).map_err(|e| format!("it couldn't be written here ({e})"))?;
                bytes.fetch_add(n as u64, Ordering::Relaxed);
                moved.lock().unwrap_or_else(|e| e.into_inner()).0 = Instant::now();
            }
            Ok(())
        })();
        moved.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
        r
    }
}

/// A number the pod's script wrote, as text or as a number.
fn num(v: &Value, k: &str) -> f64 {
    let n = js::number(v.get(k));
    if n.is_finite() { n } else { 0.0 }
}

fn file_bytes(f: &Value) -> f64 {
    num(f, "bytes")
}

fn say(dir: &Path, id: &str, t: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{id}.log"))) {
        let _ = writeln!(f, "{} {t}", js::slice(&js::iso_time(js::now_ms()), 19).replace('T', " "));
    }
}

/// Changes a job's record. Its fields are written one job at a time, so nothing else writes between.
fn set_live(dir: &Path, id: &str, patch: Value) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut live = live_of(dir, id);
    if !live.is_object() {
        live = json!({ "by": "lightsmith" });
    }
    for (k, v) in patch.as_object().into_iter().flatten() {
        live[k] = v.clone();
    }
    live["at"] = js::num(js::now_ms().floor());
    let _ = crate::forge::write_json(&dir.join(format!("{id}.live.json")), &live);
}

/// A file only this account can read (on Windows, the folder's own rights).
fn write_private(p: &Path, t: &str) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(p)?.write_all(t.as_bytes())
}

// ---------------------------------------------------------------- start, stop, chat, and after a restart

fn spawn(b: &Brain, cfg: &Value, id: &str, stop: Signal, work: impl FnOnce(&Job) + Send + 'static) {
    let j = Job { b: b.twin(), cfg: cfg.clone(), dir: jobs_dir(cfg), id: id.to_string(), stop, keys: keys(b, cfg) };
    let off = Off { b: b.twin(), id: id.to_string() };
    let _ = std::thread::Builder::new().name("lab-rent".into()).spawn(move || {
        let _off = off;
        work(&j);
    });
}

/// POST /api/lab/rent/start { job, lessonSet?, keepFile? }: the press on Rent.
pub(crate) fn start(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    if cfg.get("labForgeStart") != Some(&json!(true)) {
        return Err("Turn on \"Allow the Lab to rent GPUs\" first.".into());
    }
    let job = clean_job(get(bd, "job").unwrap_or(&json!({})));
    let name = js::string_or_empty(job.get("name"));
    if name.is_empty() {
        return Err("Give the files a name.".into());
    }
    let dir = jobs_dir(cfg);
    // One that may still have a GPU counts as running, also when nothing here watches it.
    if crate::lab_rent::jobs(b, cfg).iter().any(|j| j["live"]["by"] == "lightsmith" && j["lost"] == json!(true)) {
        return Err("An earlier rented job may still have its GPU. Stop that one first.".into());
    }
    let stamp: String = js::iso_time(js::now_ms()).chars().filter(char::is_ascii_digit).take(14).collect();
    let slug: String = crate::place::slug_of(&name).chars().take(30).collect();
    let id = format!("{}-{stamp}", slug.trim_matches('-')).trim_matches('-').to_string();
    if !id_ok(&id) {
        return Err("Give the files a name with letters or digits.".into());
    }
    // What a cut counts its experts with is read before anything starts.
    let mut inputs: Option<(&str, String)> = None;
    match job.pointer("/cut/count_on").and_then(Value::as_str) {
        Some("lessons") => {
            let want = js::string_or_empty(bd.get("lessonSet"));
            let set = crate::lab::lesson_sets(cfg).into_iter().find(|s| s["id"] == json!(want)).ok_or("Pick the lesson set to count the experts with.")?;
            let skills = crate::lab_cut::lesson_skills(Path::new(&js::string_or_empty(cfg.get("dataDir"))), &json!({ "kind": "file", "file": set["file"] }))?;
            let text = skills.into_iter().flat_map(|s| s.1).collect::<Vec<_>>().join("\n");
            if text.len() < 20_000 {
                return Err(format!("{} is too small to count experts with (it needs a few pages). Pick a bigger set, or general texts.", js::string_or_empty(set.get("name"))));
            }
            if text.len() > 60 << 20 {
                return Err(format!("{} is too big to send to the GPU. Pick a smaller set, or general texts.", js::string_or_empty(set.get("name"))));
            }
            inputs = Some(("-lessons.txt", text));
        }
        Some("file") => {
            let k = js::read_json(Path::new(&js::string_or_empty(bd.get("keepFile")))).unwrap_or(Value::Null);
            if !k["layers"].is_array() {
                return Err("That keep file has no list of experts in it.".into());
            }
            inputs = Some(("-keep.json", json!({ "layers": k["layers"] }).to_string()));
        }
        _ => {}
    }
    let stop = b.lab.rents().begin(&id).ok_or("A rented job is already running. One at a time.")?;
    let made = std::fs::create_dir_all(&dir)
        .and_then(|_| inputs.map_or(Ok(()), |(end, t)| std::fs::write(dir.join(format!("{id}{end}")), t)))
        .and_then(|_| crate::forge::write_json(&dir.join(format!("{id}.json")), &job));
    if let Err(e) = made {
        b.lab.rents().on().remove(&id);
        return Err(format!("The Lab's folder couldn't be written ({e})."));
    }
    set_live(&dir, &id, json!({ "state": "checking", "step": "Checking everything before renting" }));
    spawn(b, cfg, &id, stop, move |j| j.go(job));
    Ok(json!({ "started": id }))
}

/// POST /api/lab/rent/stop { id }: the GPU is deleted now.
pub(crate) fn stop(b: &Brain, cfg: &Value, id: &str, live: &Value) -> Result<Value, String> {
    if let Some(s) = b.lab.rents().on().get(id) {
        s.abort();
        return Ok(json!({ "stopping": id }));
    }
    let dir = jobs_dir(cfg);
    if !going(live) && live["podLeft"] != json!(true) {
        return Ok(json!({ "stopped": id }));
    }
    let k = keys(b, cfg);
    let mut pod = js::string_or_empty(live.get("podId"));
    if pod.is_empty() && live["podName"].is_string() {
        let found = pod_named(b.fetch.as_ref(), live["podName"].as_str().unwrap_or(""), &k).map_err(|e| format!("RunPod couldn't be asked whether the GPU is running ({e}). Look on RunPod's website."))?;
        pod = found.map(|p| js::string_or_empty(p.get("id"))).unwrap_or_default();
    }
    if !pod.is_empty() {
        delete(b.fetch.as_ref(), &pod, &k).map_err(|e| format!("The GPU couldn't be deleted ({e}). Delete {pod} on RunPod's website now."))?;
    }
    let _ = std::fs::remove_file(dir.join(format!("{id}.key")));
    say(&dir, id, "stopped; the GPU is deleted");
    set_live(&dir, id, json!({ "state": "stopped", "step": "You stopped it. The GPU is deleted.", "chatReady": false, "podLeft": false }));
    Ok(json!({ "stopped": id }))
}

/// POST /api/lab/rent/chat { id, messages, think? }: one answer from the rented GPU. Its words come as `rent-text`
/// events while it writes; the answer comes back whole, with its speed.
pub(crate) fn chat(b: &Brain, dir: &Path, id: &str, job: &Value, live: &Value, messages: Vec<Value>, think: bool) -> Result<Value, String> {
    if !messages.last().is_some_and(|m| m["role"] == "user") {
        return Err("Type a message.".into());
    }
    let key = std::fs::read_to_string(dir.join(format!("{id}.key"))).unwrap_or_default().trim().to_string();
    let stop = b.lab.rents().on().get(id).cloned();
    let (Some(stop), false) = (stop, key.is_empty()) else { return Err("That chat has ended.".into()) };
    let model = js::string_or_empty(job.pointer("/source/file"));
    let r = Remote { name: "The rented GPU".into(), base: format!("https://{}-8766.proxy.runpod.net/v1", js::string_or_empty(live.get("podId"))), key, model: model.clone(), style: Style::Lamplight, extra: Extra { plain: true, usage: true, max_tokens: None, effort: None } };
    // Qwen 4 always gets its effort (owner's rule): off, or low when the user asks for thinking.
    let (family, think) = (family_of(&model), if think { Think::On } else { Think::Off });
    let mut body = json!({ "model": model, "messages": messages, "stream": true });
    if let Some(kw) = think_kwargs(family, think) {
        body["chat_template_kwargs"] = kw;
    }
    if let Some(e) = think_top(family, think) {
        body["reasoning_effort"] = json!(e);
    }
    let used = || {
        let _ = std::fs::write(dir.join(format!("{id}.used")), js::num_text(js::now_ms().floor()));
    };
    used();
    let (mut text, mut told) = (String::new(), Instant::now());
    let got = remote::chat(b.fetch.as_ref(), &r, &body, stop.flag(), &mut |w| {
        text.push_str(w);
        if told.elapsed() >= Duration::from_millis(150) {
            told = Instant::now();
            b.lab.broadcast(b, json!({ "type": "rent-text", "id": id, "text": text }));
        }
    });
    used();
    let got = got.map_err(|f| match f {
        Fail::Stopped => "The chat was stopped.".to_string(),
        Fail::Lost(m) | Fail::Server(m) => format!("The GPU didn't answer: {m}"),
    })?;
    let tps = got.timings.as_ref().and_then(|t| t["predicted_per_second"].as_f64()).unwrap_or(0.0);
    Ok(json!({ "text": crate::lab_play::no_think(&got.content), "tps": js::num(js::round(tps * 10.0) / 10.0) }))
}

/// When the app starts: a job that was running when it closed is watched again (its GPU went on), and one that was
/// being rented is looked for by name. Only Lightsmith's own jobs, never Bob's.
pub fn pick_up(b: &Brain) {
    let cfg = b.cfg();
    let dir = jobs_dir(&cfg);
    let mine: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".live.json").map(str::to_string))
        .filter(|id| id_ok(id))
        .map(|id| (id.clone(), live_of(&dir, &id)))
        .filter(|(id, l)| l["by"] == "lightsmith" && going(l) && !b.lab.rents().has(id))
        .collect();
    for (id, live) in mine {
        let job = js::read_json(&dir.join(format!("{id}.json"))).unwrap_or(json!({}));
        if live["state"] == "checking" {
            set_live(&dir, &id, json!({ "state": "stopped", "step": "Lightsmith closed before anything was rented." }));
            continue;
        }
        let Some(stop) = b.lab.rents().begin(&id) else { continue };
        say(&dir, &id, "Lightsmith opened again; watching this job again");
        spawn(b, &cfg, &id, stop, move |j| {
            if live["podId"].as_str().is_some_and(|p| !p.is_empty()) {
                j.watch(job)
            } else {
                j.find_and_watch(job, live["podName"].as_str().unwrap_or(""))
            }
        });
    }
}
