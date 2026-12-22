// The Playground's and My Lab's own jobs share one shape (lab-jobs.js): the checks every Lab job makes (canStart),
// asking before Bob's own brain leaves the card (makeRoom), a run on the Lab's run list worked on its own thread
// (runJob), a log per page (pageLog) and one chat request to a Lab server at temperature 0 with thinking off
// (chatOnce). Each page only says what its steps do.
//
// Divergences, on purpose: chatOnce is streamed with a connect timeout and the /health check while the server is
// quiet (agent/stream.rs); Node gives it ten minutes whole. A job that panics is marked failed when its thread ends
// (JobEnd), so the page never shows a job nothing runs.

use crate::agent::jsre;
use crate::agent::stream::{self, Fail, Wait};
use crate::js;
use crate::lab::lab_dir;
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_run::{dir_log, new_run_id, Job, JobEnd};
use crate::lab_view::run_view;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::cell::Cell;
use std::time::Instant;

/// A Lab job's answer: its value, or 400 with the words of its throw.
pub fn reply(r: Result<Value, String>) -> Reply {
    match r {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

/// lab-pages.js pagesRoute, its POST half: the Lab must be on; each page answers its own requests, and a request no
/// page knows is 404 "no". A page's answer is (status, error) when it refuses.
pub fn pages_post(b: &Brain, c: &Call) -> Reply {
    if !crate::lab::lab_on(&b.cfg()) {
        return Reply::err(403, "The Lab is off.");
    }
    let bd = crate::lab_jobs::body(c);
    let rest = c.path.strip_prefix("/api/lab/").unwrap_or("");
    let (page, what) = rest.split_once('/').unwrap_or((rest, ""));
    let r = match page {
        "turbo" => crate::lab_turbo::post(b, what, &bd, c.local),
        "context" => crate::lab_context::post(b, what, &bd, c.local),
        "plus" => crate::lab_plus::post(b, what, &bd, c.local),
        "watch" => crate::lab_watch::post(b, what, &bd, c.local),
        _ => None,
    };
    match r {
        Some(Ok(v)) => Reply::ok(v),
        Some(Err((status, e))) => Reply::err(status, &e),
        None => Reply::err(404, "no"),
    }
}

/// pageLog: a log for one page's job, <lab>/<page>/lab.log.
pub fn page_log(cfg: &Value, page: &str) -> impl Fn(&str) {
    dir_log(lab_dir(cfg).join(page))
}

/// What a job is called and the steps it shows.
pub struct Spec {
    pub kind: String,
    pub name: String,
    pub from: Value,
    pub from_name: Value,
    pub steps: Vec<(String, String)>,
    /// The error a stopped run shows (runJob's `stopped`, "You stopped it." by default).
    pub stopped: String,
    /// runJob names no step once the run is done; a page's own runner (Measure) leaves the last one named.
    pub clear_step: bool,
}

impl Spec {
    pub fn new(kind: &str, name: String, from: Value, from_name: Value, steps: Vec<(String, String)>) -> Spec {
        Spec { kind: kind.into(), name, from, from_name, steps, stopped: "You stopped it.".into(), clear_step: true }
    }
}

/// What a job's work is handed: its brain, its run's id, Stop, and runJob's set and progress.
pub struct Ctx<'a> {
    pub b: &'a Brain,
    pub cfg: Value,
    pub id: String,
    pub stop: Signal,
    last: Cell<Option<Instant>>,
}

impl Ctx<'_> {
    /// set(id, state, label): a step's state (and label), the run's step and its label, told.
    pub fn set(&self, step: &str, state: &str, label: Option<&str>) {
        let mut found = false;
        self.b.lab.update(&self.cfg, &self.id, |r| {
            if let Some(s) = r["steps"].as_array_mut().and_then(|a| a.iter_mut().find(|s| s["id"] == step)) {
                s["state"] = json!(state);
                if let Some(l) = label.filter(|l| !l.is_empty()) {
                    s["label"] = json!(l);
                }
                let l = s["label"].clone();
                r["step"] = json!(step);
                r["stepLabel"] = l;
                found = true;
            }
        });
        if found {
            self.b.lab.tell(self.b, &self.cfg, &self.id, |_| {});
        }
    }

    /// progress(pc, label): the run's progress, on the events stream at most every 1.5 seconds (not saved).
    pub fn progress(&self, pc: f64, label: Option<&str>) {
        let r = self.b.lab.update(&self.cfg, &self.id, |r| {
            r["progress"] = js::num(js::round(pc).clamp(0.0, 100.0));
            if let Some(l) = label.filter(|l| !l.is_empty()) {
                r["stepLabel"] = json!(l);
            }
        });
        if self.last.get().is_none_or(|t| t.elapsed().as_millis() > 1500) {
            self.last.set(Some(Instant::now()));
            self.b.lab.broadcast(self.b, json!({ "type": "lab", "run": run_view(&r) }));
        }
    }

    /// What the run is doing now, its progress left as it is.
    pub fn say(&self, label: &str) {
        let r = self.b.lab.update(&self.cfg, &self.id, |r| r["stepLabel"] = json!(label));
        self.b.lab.broadcast(self.b, json!({ "type": "lab", "run": run_view(&r) }));
    }

    pub fn stopped(&self) -> bool {
        self.stop.aborted()
    }
}

/// runJob: a run record on the Lab's list, `work` on its own thread. Its value is the report; an error marks the run
/// failed (or stopped, when Stop was pressed). Gives `{ started }`.
pub fn run_job<F>(b: &Brain, cfg: &Value, spec: Spec, work: F) -> Result<Value, String>
where
    F: FnOnce(&Ctx) -> Result<Value, String> + Send + 'static,
{
    let now = js::now_ms().floor();
    let id = new_run_id(now);
    let run = json!({
        "id": id, "kind": spec.kind, "name": spec.name, "from": spec.from, "fromName": spec.from_name, "state": "running", "at": js::num(now),
        "steps": spec.steps.iter().map(|(i, l)| json!({ "id": i, "label": l, "state": "waiting" })).collect::<Vec<_>>(), "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(cfg, run.clone(), Job { id: id.clone(), kind: spec.kind.clone(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let cfg2 = cfg.clone();
    let rid = id.clone();
    std::thread::Builder::new()
        .name(format!("lab-{}", spec.kind))
        .spawn(move || {
            let _end = JobEnd::new(twin.twin(), rid.clone());
            let ctx = Ctx { b: &twin, cfg: cfg2.clone(), id: rid.clone(), stop, last: Cell::new(None) };
            let res = work(&ctx);
            let lab = twin.lab.clone();
            let done = match res {
                Ok(report) => {
                    let clear = spec.clear_step;
                    lab.update(&cfg2, &rid, |r| {
                        r["report"] = report;
                        r["state"] = json!("done");
                        if clear {
                            r["step"] = json!("");
                        }
                        r["stepLabel"] = json!("");
                        r["progress"] = json!(100);
                    });
                    json!({ "type": "lab-done", "name": spec.name, "ok": true })
                }
                Err(e) => {
                    let aborted = ctx.stopped();
                    let err = if aborted { spec.stopped.clone() } else { e };
                    lab.update(&cfg2, &rid, |r| {
                        r["state"] = json!(if aborted { "stopped" } else { "failed" });
                        r["error"] = json!(err);
                        if let Some(s) = r["steps"].as_array_mut().and_then(|a| a.iter_mut().find(|s| s["state"] == "running")) {
                            s["state"] = json!("failed");
                        }
                    });
                    json!({ "type": "lab-done", "name": spec.name, "ok": false, "error": err })
                }
            };
            lab.broadcast(&twin, done);
            lab.end(&rid);
            lab.tell(&twin, &cfg2, &rid, |_| {});
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// What one chat request got: the words, thinking taken out and trimmed, and the server's timings.
pub struct Chat {
    pub text: String,
    pub timings: Value,
}

/// One streamed chat request to a Lab server: (status, the error body when it isn't 200, the words, the timings).
pub fn stream_chat(port: u16, body: Value, stop: &Signal) -> Result<(u16, String, String, Value), String> {
    stream_words(port, body, stop, &mut |_| {})
}

/// stream_chat, with each piece of the answer also given to `on_word` as it comes.
pub fn stream_words(port: u16, mut body: Value, stop: &Signal, on_word: &mut dyn FnMut(&str)) -> Result<(u16, String, String, Value), String> {
    body["stream"] = json!(true);
    let (mut content, mut timings) = (String::new(), json!({}));
    let res = stream::events(port, "/v1/chat/completions", &body.to_string(), &Wait::default(), stop.flag(), &mut |line| {
        let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
        if let Some(e) = ev.get("error") {
            return Err(Fail::Server(e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string())));
        }
        if let Some(t) = ev.get("timings") {
            timings = t.clone();
        }
        if let Some(c) = ev.pointer("/choices/0/delta/content").and_then(Value::as_str) {
            content.push_str(c);
            on_word(c);
        }
        Ok(())
    });
    if stop.aborted() {
        return Err(STOPPED.into());
    }
    let (status, text) = res.map_err(|f| match f {
        Fail::Stopped => STOPPED.to_string(),
        Fail::Lost(m) | Fail::Server(m) => m,
    })?;
    js::normalize(&mut timings);
    Ok((status, text, content, timings))
}

/// `.replace(/<think>[\s\S]*?<\/think>/g, '').trim()`.
pub fn no_think(s: &str) -> String {
    js::trim(&jsre::replace(r"<think>[\s\S]*?<\/think>", "g", s, "")).to_string()
}

/// chatOnce: `{ messages, temperature: 0, max_tokens, cache_prompt, chat_template_kwargs: { enable_thinking: false } }`.
pub fn chat_once(port: u16, messages: &[Value], max_tokens: u64, cache: bool, stop: &Signal) -> Result<Chat, String> {
    let body = json!({ "messages": messages, "temperature": 0, "max_tokens": max_tokens, "cache_prompt": cache, "chat_template_kwargs": { "enable_thinking": false } });
    let (status, err, content, timings) = stream_chat(port, body, stop)?;
    if status != 200 {
        return Err(format!("The brain answered {status}: {}", js::slice(&err, 200)));
    }
    Ok(Chat { text: no_think(&content), timings })
}

/// A timing as a number (0 when it isn't one).
pub fn timing(t: &Value, k: &str) -> f64 {
    let n = js::number(t.get(k));
    if n.is_finite() {
        n
    } else {
        0.0
    }
}

/// `Math.round(x * 10) / 10`.
pub fn round1(x: f64) -> f64 {
    js::round(x * 10.0) / 10.0
}

/// `<lab>/<page>/<slug>.json`'s records with this one first, the newest `keep` (writeJson: spaced by one, via .part).
pub fn keep_record(file: &std::path::Path, rec: &Value, keep: usize) -> Result<(), String> {
    let old = js::read_json_strict(file).filter(Value::is_array).unwrap_or(json!([]));
    let mut all = vec![rec.clone()];
    all.extend(old.as_array().cloned().unwrap_or_default());
    all.truncate(keep);
    crate::lab_jobs::write_json(file, &Value::Array(all)).map_err(|e| e.to_string())
}

/// The ISO date of a time (`new Date(t).toISOString().slice(0, 10)`).
pub fn day(ms: f64) -> String {
    js::slice(&js::iso_time(ms), 10)
}

/// The run's id for a job's records: `Date.now()` as the Lab reads it.
pub fn now() -> f64 {
    js::now_ms().floor()
}
