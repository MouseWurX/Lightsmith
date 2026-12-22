//! Jobs on a rented GPU or a pay-per-answer service (Bob's rental.js: Machines, Rentals): the Hire it card, starting a
//! machine, waiting for its model, the chat on it, the limits, what it cost, and stopping it.
//!
//! Money rules, all kept here:
//! - Nothing is hired without a press on the Hire it card, also with Skip approvals on. A press holds for that rental
//!   until about $1 more is spent.
//! - The three limits (a month, a job, minutes a machine may run) start at 0, and each one a rental needs must be set.
//! - One machine per rental, stopped 30 seconds after the last job using it ends, at a limit, on Stop, when the rental
//!   is removed, and when it doesn't come up. A stop that fails keeps the machine on the "still running" list, with
//!   its Stop button.
//! - A machine also carries its own timer, in case this computer goes off. RunPod's is proven in Bob; Vast.ai's is
//!   unproven in our lab, as we have yet to test. Lambda has none that ends the bill (a shut down instance bills until it
//!   is terminated), and its card says so.
//! - A create request whose answer was lost may still have made a machine: it is looked for by its own name and removed.
//! - Machines are named `lightsmith-rental-...`. Only machines with that name are listed or stopped, so Bob's own
//!   (`bob-rental-...`) are never touched.
//!
//! Every request goes through the desk's way to the web (`Fetch::send_web`), so a key is only ever on curl's standard
//! input. The account key goes to its own service and never to a machine, which gets a random one of its own.
//! Tests use a fake `Fetch`: none reaches a real service.

use crate::agent::live::Desk;
use crate::agent::remote::{Extra, Remote, Style};
use crate::js::{self, get, truthy};
use crate::outside::{Cut, Fetch};
use crate::rent;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Every machine Lightsmith starts has this at the start of its name.
pub const PREFIX: &str = "lightsmith-rental-";
/// The chat memory a machine's server is started with.
pub const MACHINE_CTX: u64 = 32768;
/// The chat memory counted on for a pay-per-answer model. The service refuses a longer chat than its model takes, and
/// the job then goes on here.
const ANSWER_CTX: u64 = 131072;
/// llamacpp.js MAX_REPLY_TOKENS.
const MAX_REPLY: u64 = 32768;
const PORT: u16 = 8000;
const RUNPOD: &str = "https://api.runpod.io/v2";
const VAST: &str = "https://console.vast.ai/api/v0";
const LAMBDA: &str = "https://cloud.lambda.ai/api/v1";
/// A management call's limit (these are not model servers).
const CALL_LIMIT: Duration = Duration::from_secs(30);

/// How long to wait and how often to look; tests pass short ones.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// Between looks at a machine that is starting, and how long it may take.
    pub look: Duration,
    pub up_limit: Duration,
    /// Between rounds of the watch, and how long a machine nobody uses is kept.
    pub watch: Duration,
    pub idle_ms: i64,
}

impl Default for Pace {
    fn default() -> Self {
        Pace { look: Duration::from_secs(10), up_limit: Duration::from_secs(20 * 60), watch: Duration::from_secs(5), idle_ms: 30_000 }
    }
}

// ---------- the services ----------

/// Why a management call failed.
#[derive(Debug, Clone, PartialEq)]
enum Failed {
    /// The service answered with an error.
    Said { host: String, status: u16, text: String },
    /// No answer came: whether the request was carried out is not known.
    Lost { host: String, why: String },
}

impl Failed {
    fn status(&self) -> u16 {
        match self {
            Failed::Said { status, .. } => *status,
            Failed::Lost { .. } => 0,
        }
    }
    fn words(&self) -> String {
        match self {
            Failed::Said { host, status, text } => format!("{host} answered {status}: {text}"),
            Failed::Lost { host, why } => format!("{host} gave no answer ({why})"),
        }
    }
}

/// The key taken out of a service's words.
fn scrub(text: &str, key: &str) -> String {
    if key.len() >= 8 {
        text.replace(key, "[key]")
    } else {
        text.to_string()
    }
}

fn one_line(v: Option<&Value>) -> String {
    let t: String = js::string_or_empty(v).chars().map(|c| if c.is_control() || c == '<' || c == '>' { ' ' } else { c }).collect();
    js::slice(js::trim(&t), 200)
}

/// One service's management API, with the account key.
struct Service<'a> {
    fetch: &'a dyn Fetch,
    key: &'a str,
}

impl Service<'_> {
    fn call(&self, method: &str, url: &str, body: Option<&Value>) -> Result<Value, Failed> {
        let host = url.trim_start_matches("https://").split('/').next().unwrap_or("").to_string();
        let headers = vec![("Content-Type".to_string(), "application/json".to_string()), ("Authorization".to_string(), format!("Bearer {}", self.key))];
        let sent = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let (status, text) = ask(self.fetch, method, url, &headers, &sent, CALL_LIMIT).map_err(|e| Failed::Lost { host: host.clone(), why: scrub(&e, self.key) })?;
        if !(200..300).contains(&status) {
            return Err(Failed::Said { host, status, text: js::slice(&scrub(&text, self.key), 200) });
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

/// One request read whole, cut after `limit`.
pub(crate) fn ask(fetch: &dyn Fetch, method: &str, url: &str, headers: &[(String, String)], body: &[u8], limit: Duration) -> Result<(u16, String), String> {
    let cut = Cut::new();
    let (done, over) = std::sync::mpsc::channel::<()>();
    let c = cut.clone();
    std::thread::spawn(move || {
        if over.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            c.cut();
        }
    });
    let r = fetch.send_web(method, url, headers, body, &cut).and_then(|mut o| {
        let mut buf = Vec::new();
        o.body.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        Ok((o.status, String::from_utf8_lossy(&buf).into_owned()))
    });
    drop(done);
    if cut.is_cut() {
        return Err(format!("no answer in {} seconds", limit.as_secs()));
    }
    r
}

/// rental.js modelSpec: a GGUF file on Hugging Face ("owner/repo/file.gguf") runs on llama.cpp, anything else on vLLM.
struct Spec {
    repo: String,
    file: Option<String>,
}

fn spec_of(model: &str) -> Spec {
    if !rent::is_gguf_spec(model) {
        return Spec { repo: model.to_string(), file: None };
    }
    let m = if model.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("hf:")) { &model[3..] } else { model };
    let mut it = m.splitn(3, '/');
    let (owner, repo, file) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
    Spec { repo: format!("{owner}/{repo}"), file: Some(file.to_string()) }
}

impl Spec {
    fn image(&self) -> &'static str {
        if self.file.is_some() {
            "ghcr.io/ggml-org/llama.cpp:server-cuda"
        } else {
            "vllm/vllm-openai:latest"
        }
    }
}

/// Text as one word for the machine's shell.
fn quoted(t: &str) -> String {
    format!("'{}'", t.replace('\'', "'\\''"))
}

/// rental.js serverCommand: the model server, ended by its timer. When it ends early its last lines stay in the
/// service's log for two minutes; then `after` removes the machine. `token` is the machine's own key.
fn server_command(model: &str, minutes: f64, cards: f64, after: &str, token: &str) -> String {
    let spec = spec_of(model);
    let secs = js::round(minutes * 60.0).max(60.0) as u64;
    let run = match &spec.file {
        Some(f) => format!("/app/llama-server --host 0.0.0.0 --port {PORT} -ngl 999 -c {MACHINE_CTX} --jinja --api-key {token} --hf-repo {} --hf-file {}", quoted(&spec.repo), quoted(f)),
        None => format!("python3 -m vllm.entrypoints.openai.api_server --host 0.0.0.0 --port {PORT} --model {} --max-model-len {MACHINE_CTX} --enable-auto-tool-choice --tool-call-parser hermes --api-key {token}{}", quoted(&spec.repo), if cards > 1.0 { format!(" --tensor-parallel-size {cards}") } else { String::new() }),
    };
    let log = "/tmp/lightsmith-server.log";
    format!("(timeout {secs} {run}; echo \"server-exit $?\") 2>&1 | tee {log}; if ! grep -q '^server-exit 124$' {log}; then echo '--- The model server stopped early. Its last lines:'; tail -n 50 {log}; sleep 120; fi; {after}")
}

/// A machine that was started.
#[derive(Debug, Clone, Default, PartialEq)]
struct Made {
    id: String,
    url: String,
    per_hour: Option<f64>,
}

pub(crate) fn list_of<'a>(j: &'a Value, key: &str) -> Vec<&'a Value> {
    j.as_array().or_else(|| j.get(key).and_then(Value::as_array)).map(|a| a.iter().collect()).unwrap_or_default()
}

pub(crate) fn hourly(p: &Value) -> Option<f64> {
    p.get("cost").and_then(Value::as_f64).or_else(|| p.get("costPerHr").and_then(Value::as_f64))
}

fn text_of(v: Option<&Value>) -> String {
    js::string_or_empty(v)
}

impl Service<'_> {
    /// Machines.deleteCheck (RunPod): a key that can start a machine but not remove one would leave it billing, so it
    /// is asked to remove one that can't exist first.
    fn can_delete(&self) -> Result<(), String> {
        match self.call("DELETE", &format!("{RUNPOD}/pods/zzzznotapod000"), None) {
            Err(e) if [401, 403].contains(&e.status()) => Err(format!("This RunPod key can't remove machines ({}), so a machine started with it could never be stopped. Nothing was started. Make a key that can read and write pods, then try again.", js::slice(&e.words(), 120))),
            _ => Ok(()),
        }
    }

    /// A create call that got no answer may still have made the machine: anything with its name is removed. The words
    /// say what was found.
    fn undo_lost(&self, service: &str, name: &str, why: &str) -> String {
        match self.left(service) {
            Err(_) => format!("{why} It isn't known whether a machine was started. Look on the service's website for one named {name} and end it there."),
            Ok(l) => {
                let mine: Vec<&Value> = l.iter().filter(|m| m["name"] == name).collect();
                if mine.iter().all(|m| self.stop(service, &text_of(m.get("id"))).is_ok()) {
                    format!("{why} Nothing is running there.")
                } else {
                    format!("{why} A machine named {name} was started and could not be stopped. End it on the service's website.")
                }
            }
        }
    }

    /// Machines.start for a machine by the minute.
    fn start(&self, r: &Value, name: &str, minutes: f64, token: &str, note: &dyn Fn(String)) -> Result<Made, String> {
        let service = text_of(get(r, "service"));
        let model = text_of(get(r, "model"));
        let (spec, cards, what) = (spec_of(&model), rent::cards_of(r), rent::cards_text(r));
        let card = rent::card_row(r).ok_or("This rental has no card size. Edit it in Settings, Rented GPUs.")?;
        let names = |k: &str| -> Vec<String> { card[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
        match service.as_str() {
            "runpod" => {
                self.can_delete()?;
                note(format!("Starting {what} on RunPod."));
                let cmd = server_command(&model, minutes, cards, "runpodctl remove pod $RUNPOD_POD_ID", token);
                let mut last = String::new();
                for gpu in names("runpod") {
                    let body = json!({ "name": name, "image": spec.image(), "gpu": { "id": gpu, "count": cards as u64 }, "disk": 60, "ports": [format!("{PORT}/http")], "entrypoint": ["/bin/sh", "-c"], "cmd": [cmd] });
                    match self.call("POST", &format!("{RUNPOD}/pods"), Some(&body)) {
                        Ok(j) => {
                            let id = text_of(j.get("id"));
                            if id.is_empty() {
                                return Err(self.undo_lost("runpod", name, "RunPod gave the machine no id."));
                            }
                            return Ok(Made { url: format!("https://{id}-{PORT}.proxy.runpod.net/v1"), id, per_hour: hourly(&j) });
                        }
                        Err(e @ Failed::Lost { .. }) => return Err(self.undo_lost("runpod", name, &format!("{}.", e.words()))),
                        Err(e) => {
                            last = e.words();
                            // A refused key, balance or request: another card would be refused the same way.
                            if [401, 402, 403, 413, 422].contains(&e.status()) {
                                break;
                            }
                        }
                    }
                }
                Err(last)
            }
            "vast" => {
                note(format!("Looking for {what} on Vast.ai."));
                let q = json!({ "verified": { "eq": true }, "rentable": { "eq": true }, "num_gpus": { "eq": cards as u64 }, "gpu_ram": { "gte": card["vastGB"].as_u64().unwrap_or(0) * 1000 }, "disk_space": { "gte": 60 }, "inet_down": { "gte": 500 }, "type": "on-demand", "order": [["dph_total", "asc"]], "limit": 5 });
                let found = self.call("PUT", &format!("{VAST}/bundles/"), Some(&q)).map_err(|e| e.words())?;
                let offer = found["offers"].as_array().and_then(|a| a.first()).cloned().ok_or_else(|| format!("Vast.ai has no {what} free right now. Try another card size, or later."))?;
                let price = offer["dph_total"].as_f64();
                note(format!("Renting {} on Vast.ai, about {} an hour.", offer["gpu_name"].as_str().unwrap_or("a card"), rent::money_text(price.unwrap_or(0.0))));
                // The machine's own key ends only that machine. Unproven in our lab, as we have yet to test.
                let gone = format!("curl -s -X DELETE -H \"Authorization: Bearer $CONTAINER_API_KEY\" {VAST}/instances/$CONTAINER_ID/ || vastai destroy instance $CONTAINER_ID");
                let cmd = server_command(&model, minutes, cards, &gone, token);
                let body = json!({ "client_id": "me", "image": spec.image(), "disk": 60, "label": name, "onstart": cmd, "env": { format!("-p {PORT}:{PORT}"): "1" }, "runtype": "ssh" });
                match self.call("PUT", &format!("{VAST}/asks/{}/", js::string(offer.get("id"))), Some(&body)) {
                    Ok(j) if truthy(j.get("new_contract")) => Ok(Made { id: js::string(j.get("new_contract")), url: String::new(), per_hour: price }),
                    Ok(_) => Err(self.undo_lost("vast", name, "Vast.ai didn't start the machine.")),
                    Err(e @ Failed::Lost { .. }) => Err(self.undo_lost("vast", name, &format!("{}.", e.words()))),
                    Err(e) => Err(e.words()),
                }
            }
            "lambda-machine" => {
                let keys = self.call("GET", &format!("{LAMBDA}/ssh-keys"), None).map_err(|e| e.words())?;
                let ssh = text_of(keys.pointer("/data/0/name"));
                if ssh.is_empty() {
                    return Err("Lambda needs an SSH key on your account before it starts a machine (cloud.lambda.ai, SSH keys). Add one, then try again.".into());
                }
                let types = self.call("GET", &format!("{LAMBDA}/instance-types"), None).map_err(|e| e.words())?;
                let pick = names("lambda").iter().map(|t| t.replacen("gpu_1x_", &format!("gpu_{cards}x_"), 1)).find_map(|t| {
                    let row = types["data"].get(&t)?;
                    let region = row["regions_with_capacity_available"][0]["name"].as_str()?.to_string();
                    Some((t, region, row["instance_type"]["price_cents_per_hour"].as_f64()))
                });
                let (kind, region, cents) = pick.ok_or_else(|| format!("Lambda has no {what} free right now. Try another card size or count, or later."))?;
                note(format!("Starting {kind} on Lambda ({region}), about {} an hour.", rent::money_text(cents.unwrap_or(0.0) / 100.0)));
                let cmd = server_command(&model, minutes, cards, "true", token);
                let docker = format!("docker run --gpus all -p {PORT}:{PORT} --rm --entrypoint /bin/sh {} -c {}; shutdown -h now", spec.image(), quoted(&cmd));
                let user_data = format!("#cloud-config\nruncmd:\n  - [ sh, -c, {} ]\n", Value::String(docker));
                let body = json!({ "region_name": region, "instance_type_name": kind, "ssh_key_names": [ssh], "quantity": 1, "name": name, "user_data": user_data });
                match self.call("POST", &format!("{LAMBDA}/instance-operations/launch"), Some(&body)) {
                    Ok(j) => match text_of(j.pointer("/data/instance_ids/0")) {
                        id if id.is_empty() => Err(self.undo_lost("lambda-machine", name, "Lambda gave the machine no id.")),
                        id => Ok(Made { id, url: String::new(), per_hour: cents.map(|c| c / 100.0) }),
                    },
                    Err(e @ Failed::Lost { .. }) => Err(self.undo_lost("lambda-machine", name, &format!("{}.", e.words()))),
                    Err(e) => Err(e.words()),
                }
            }
            _ => Err("This service doesn't rent machines.".into()),
        }
    }

    /// Machines.address and gone in one look: the machine's address once it has one, or why it can't come up. A look
    /// that fails another way (the network, a slow answer) says nothing about the machine.
    fn look(&self, service: &str, id: &str) -> Result<String, String> {
        let missing = |s: &str| Err(format!("{s} has no machine {id} any more: it was removed before the model was ready. The service's log page for it may say why."));
        let (url, host) = match service {
            "runpod" => (format!("{RUNPOD}/pods/{id}"), "RunPod"),
            "vast" => (format!("{VAST}/instances/{id}/"), "Vast.ai"),
            _ => (format!("{LAMBDA}/instances/{id}"), "Lambda"),
        };
        let j = match self.call("GET", &url, None) {
            Ok(j) => j,
            Err(e) if e.status() == 404 => return missing(host),
            Err(_) => return Ok(String::new()),
        };
        let ended = |st: &str, why: String| Err(format!("The {host} machine stopped before the model was ready ({st}{}).", if why.is_empty() { String::new() } else { format!(": {why}") }));
        match service {
            "runpod" => {
                let st = Some(text_of(j.get("desiredStatus"))).filter(|s| !s.is_empty()).unwrap_or_else(|| text_of(j.get("status"))).to_lowercase();
                if ["exited", "terminated", "dead", "failed", "error"].contains(&st.as_str()) {
                    return ended(&st, one_line(j.get("lastStatusChange")));
                }
                Ok(String::new())
            }
            "vast" => {
                let i = match j.get("instances") {
                    Some(Value::Null) => return missing(host),
                    Some(i) => i.clone(),
                    None => j,
                };
                if i.as_object().is_some_and(|o| o.is_empty()) {
                    return missing(host);
                }
                let st = text_of(i.get("actual_status")).to_lowercase();
                if ["exited", "stopped", "offline"].contains(&st.as_str()) && text_of(i.get("intended_status")).to_lowercase() != "running" {
                    return ended(&st, one_line(i.get("status_msg")));
                }
                let (ip, port) = (text_of(i.get("public_ipaddr")), text_of(i.pointer(&format!("/ports/{PORT}~1tcp/0/HostPort"))));
                Ok(if ip.is_empty() || port.is_empty() { String::new() } else { format!("http://{}:{port}/v1", js::trim(&ip)) })
            }
            _ => {
                let d = &j["data"];
                let st = text_of(d.get("status")).to_lowercase();
                if ["terminated", "terminating"].contains(&st.as_str()) {
                    return ended(&st, String::new());
                }
                let ip = text_of(d.get("ip"));
                Ok(if st == "active" && !ip.is_empty() { format!("http://{ip}:{PORT}/v1") } else { String::new() })
            }
        }
    }

    /// Machines.stop. A machine that is not there any more is stopped.
    fn stop(&self, service: &str, id: &str) -> Result<(), String> {
        let r = match service {
            "runpod" => self.call("DELETE", &format!("{RUNPOD}/pods/{id}"), None),
            "vast" => self.call("DELETE", &format!("{VAST}/instances/{id}/"), None),
            "lambda-machine" => self.call("POST", &format!("{LAMBDA}/instance-operations/terminate"), Some(&json!({ "instance_ids": [id] }))),
            _ => return Ok(()),
        };
        match r {
            Err(e) if e.status() != 404 => Err(e.words()),
            _ => Ok(()),
        }
    }

    /// Machines.leftovers: the machines on the account that carry Lightsmith's name.
    fn left(&self, service: &str) -> Result<Vec<Value>, String> {
        let row = |id: String, name: Option<&Value>, since: Value, per_hour: Option<f64>| {
            let name = text_of(name);
            name.starts_with(PREFIX).then(|| json!({ "service": service, "id": id, "name": name, "since": since, "perHour": per_hour }))
        };
        let get = |url: String| self.call("GET", &url, None).map_err(|e| e.words());
        Ok(match service {
            "runpod" => list_of(&get(format!("{RUNPOD}/pods"))?, "pods").into_iter().filter_map(|p| row(text_of(p.get("id")), p.get("name"), p.get("createdAt").cloned().unwrap_or(Value::Null), hourly(p))).collect(),
            "vast" => list_of(&get(format!("{VAST}/instances/"))?, "instances").into_iter().filter_map(|p| row(text_of(p.get("id")), p.get("label"), p["start_date"].as_f64().map_or(Value::Null, |t| js::num(t * 1000.0)), p["dph_total"].as_f64())).collect(),
            "lambda-machine" => list_of(&get(format!("{LAMBDA}/instances"))?, "data").into_iter().filter(|p| p["status"] != "terminated").filter_map(|p| row(text_of(p.get("id")), p.get("name"), Value::Null, p.pointer("/instance_type/price_cents_per_hour").and_then(Value::as_f64).map(|c| c / 100.0))).collect(),
            _ => vec![],
        })
    }
}

// ---------- what is held while something is hired ----------

/// One machine, from the moment it is asked for until it is stopped.
#[derive(Debug, Clone)]
pub struct Run {
    /// The rental as it was when the machine started.
    pub rental: Value,
    pub machine: String,
    pub url: String,
    started_at: i64,
    per_hour: f64,
    starting: bool,
    jobs: Vec<String>,
    idle_since: i64,
    warned: bool,
    ticked: i64,
    token: String,
    name: String,
}

impl Run {
    /// machineCost: the minutes so far at the machine's hourly price.
    fn cost(&self, now: i64) -> f64 {
        if self.machine.is_empty() {
            return 0.0;
        }
        self.per_hour / 3_600_000.0 * (now - self.started_at).max(0) as f64
    }
    fn minutes(&self, now: i64) -> f64 {
        js::round((now - self.started_at).max(0) as f64 / 60000.0)
    }
    fn id(&self) -> String {
        text_of(get(&self.rental, "id"))
    }
}

struct Card {
    id: String,
    rental: String,
    job: String,
    at: i64,
}

#[derive(Default)]
struct Held {
    runs: Vec<Run>,
    /// The Hire it press: this rental, until the month's spending reaches this.
    ok: Option<(String, f64)>,
    cards: Vec<Card>,
    left: Vec<Value>,
    watching: bool,
}

/// What the desk holds about hired machines and services (rental.js Rentals).
#[derive(Default)]
pub struct Rentals {
    held: Mutex<Held>,
    /// One write to the spending list at a time.
    ledger: Mutex<()>,
    pace: Mutex<Pace>,
}

/// The answer to a Hire it card.
pub enum Answered {
    Old(String),
    No { job: String },
    Hired { job: String, name: String },
}

fn name_of(r: &Value) -> String {
    text_of(get(r, "name"))
}

fn service_name(r: &Value) -> String {
    rent::service_of(get(r, "service")).map(|s| text_of(s.get("name"))).unwrap_or_default()
}

fn kind_of(r: &Value) -> String {
    rent::service_of(get(r, "service")).map(|s| text_of(s.get("kind"))).unwrap_or_default()
}

/// rental.js estimate: a job's rough cost before it starts.
pub fn estimate(r: &Value, tokens_in: f64, tokens_out: f64, minutes: f64) -> f64 {
    let per = |k: &str| get(r, k).and_then(Value::as_f64).unwrap_or(0.0);
    match kind_of(r).as_str() {
        "answer" => (per("inPerM") * tokens_in + per("outPerM") * tokens_out) / 1e6,
        "machine" => rent::per_hour(r) / 60.0 * (minutes + 5.0),
        _ => rent::per_hour(r) / 60.0 * (minutes + 1.0),
    }
}

fn est_text(e: f64) -> String {
    if e >= 0.01 {
        format!("about {}", rent::money_text(e))
    } else {
        "under 1 cent".into()
    }
}

impl Rentals {
    pub fn set_pace(&self, p: Pace) {
        *self.pace.lock().unwrap() = p;
    }

    fn pace(&self) -> Pace {
        *self.pace.lock().unwrap()
    }

    /// This month's spending: the list, and what the machines running now have cost so far.
    pub fn spent(&self, d: &Desk) -> f64 {
        let now = d.now();
        let running: f64 = self.held.lock().unwrap().runs.iter().map(|r| r.cost(now)).sum();
        d.month_spent() + running
    }

    /// Whether this rental is switched on and has what it needs (its key, its endpoint), limits aside.
    pub fn ready(&self, d: &Desk, r: &Value) -> Result<(), String> {
        let st = rent::rentals_of_pub(&d.rent_cfg()).ok_or("The Rented GPUs settings could not be read.")?;
        let service = text_of(get(r, "service"));
        let kind = kind_of(r);
        if st["enabled"].get(&service) != Some(&json!(true)) {
            return Err(format!("{} is off. Turn it on in Settings, Rented GPUs.", service_name(r)));
        }
        let k = text_of(Some(&rent::key_env_for(r)));
        if k.is_empty() && service != "other" {
            return Err("This rental names no key. Edit it in Settings, Rented GPUs.".into());
        }
        // A server of the user's own (another service, no key named) may need none.
        if !k.is_empty() && d.rent_key(&k).is_empty() {
            return Err(format!("There is no {k} key on this computer yet. Add it in Settings, Rented GPUs."));
        }
        if kind == "serverless" && js::string_or_empty(get(r, "endpointId")).is_empty() {
            return Err("This RunPod serverless rental has no endpoint yet. Make one in Settings, Serverless cloud GPUs.".into());
        }
        Ok(())
    }

    /// Rentals.canStart: whether this rental may start a job costing about `est`, or what to do first.
    pub fn can_start(&self, d: &Desk, r: &Value, est: f64) -> Result<(), String> {
        self.ready(d, r)?;
        let kind = kind_of(r);
        let st = rent::rentals_of_pub(&d.rent_cfg()).ok_or("The Rented GPUs settings could not be read.")?;
        let caps = &st["caps"];
        let cap = |k: &str| caps.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let mut missing = Vec::new();
        if cap("month") <= 0.0 {
            missing.push("the most to spend in a month");
        }
        if cap("job") <= 0.0 {
            missing.push("the most one job may cost");
        }
        if kind != "answer" && cap("minutes") <= 0.0 {
            missing.push("the longest a machine may run");
        }
        if !missing.is_empty() {
            return Err(format!("Set {} first, in Settings, Rented GPUs. Every limit starts at 0.", missing.join(", ")));
        }
        let spent = self.spent(d);
        if spent >= cap("month") || spent + est > cap("month") {
            return Err(format!("That would pass this month's limit ({}; {} spent so far).", rent::money_text(cap("month")), rent::money_text(spent)));
        }
        if est > cap("job") {
            return Err(format!("That job could cost about {}, more than the limit for one job ({}).", rent::money_text(est), rent::money_text(cap("job"))));
        }
        Ok(())
    }

    /// Whether the user's press still covers this rental.
    pub fn approved(&self, d: &Desk, r: &Value) -> bool {
        let ok = self.held.lock().unwrap().ok.clone();
        ok.is_some_and(|(id, until)| get(r, "id") == Some(&json!(id)) && self.spent(d) < until)
    }

    pub fn forget(&self) {
        self.held.lock().unwrap().ok = None;
    }

    pub fn ok_until(&self) -> Value {
        self.held.lock().unwrap().ok.as_ref().map_or(Value::Null, |(id, _)| json!({ "rental": id }))
    }

    /// Rentals.offer: the Hire it card. Returns the event, its estimate in words, and why it can't be hired yet.
    pub fn offer(&self, d: &Desk, r: &Value, job: &str, tokens: f64, why: &str) -> (Value, String, String) {
        let est = estimate(r, tokens, 3000.0, 10.0);
        let blocked = self.can_start(d, r, est).err().unwrap_or_default();
        let id = crate::agent::live::new_uuid();
        let now = d.now();
        {
            let mut h = self.held.lock().unwrap();
            h.cards.retain(|c| now - c.at <= 3_600_000);
            h.cards.push(Card { id: id.clone(), rental: text_of(get(r, "id")), job: job.to_string(), at: now });
        }
        let kind = kind_of(r);
        let s = rent::service_of(get(r, "service")).cloned().unwrap_or(Value::Null);
        let ev = json!({
            "type": "offer-rent", "id": id,
            "rental": { "id": get(r, "id"), "name": name_of(r), "service": s["name"], "kind": kind, "model": get(r, "model"), "plain": truthy(s.get("plain")), "noTimer": get(r, "service") == Some(&json!("lambda-machine")), "cards": js::num(rent::cards_of(r)), "cardsText": if kind == "answer" { String::new() } else { rent::cards_text(r) } },
            "est": est_text(est), "price": rent::price_line(r), "why": why, "startMinutes": match kind.as_str() { "machine" => 5, "serverless" => 2, _ => 0 }, "blocked": blocked, "carryOn": !job.is_empty(),
        });
        d.rent_log(&format!("offered {} ({}){}", name_of(r), est_text(est), if blocked.is_empty() { String::new() } else { format!(": {blocked}") }));
        (ev, est_text(est), blocked)
    }

    /// Rentals.answer: the card was pressed. Each card is answered once.
    pub fn answer(&self, d: &Desk, id: &str, yes: bool) -> Answered {
        let now = d.now();
        let card = {
            let mut h = self.held.lock().unwrap();
            h.cards.retain(|c| now - c.at <= 3_600_000);
            h.cards.iter().position(|c| c.id == id).map(|i| h.cards.remove(i))
        };
        let Some(card) = card else { return Answered::Old("That card is too old now. Ask me again.".into()) };
        if !yes {
            d.rent_log("Not now");
            return Answered::No { job: card.job };
        }
        let Some(r) = d.rental(&card.rental) else { return Answered::Old("That rental is no longer in Settings.".into()) };
        if let Err(why) = self.can_start(d, &r, 0.0) {
            return Answered::Old(why);
        }
        let until = self.spent(d) + 1.0;
        self.held.lock().unwrap().ok = Some((card.rental, until));
        d.rent_log(&format!("hired {} (your click)", name_of(&r)));
        Answered::Hired { job: card.job, name: name_of(&r) }
    }

    /// The chat memory a rental answers with.
    pub fn ctx_of(r: &Value) -> Option<u64> {
        match kind_of(r).as_str() {
            "answer" => Some(ANSWER_CTX),
            "machine" => Some(MACHINE_CTX),
            _ => None,
        }
    }

    /// Where the rental answers now, its machine started and its model ready (rental.js chat, the part before the
    /// request). Serverless endpoints go through serverless.rs instead.
    pub fn remote(&self, d: &Desk, r: &Value, job: &str, stop: &AtomicBool, emit: &dyn Fn(Value)) -> Result<Remote, String> {
        self.can_start(d, r, 0.0)?;
        let model = text_of(get(r, "model"));
        let name = name_of(r);
        if kind_of(r) == "machine" {
            let run = self.ensure(d, r, job, stop, emit)?;
            return Ok(Remote { name, base: run.url, key: run.token, model: spec_of(&model).repo, style: Style::Open, extra: Extra { plain: true, usage: true, max_tokens: None } });
        }
        let s = rent::service_of(get(r, "service")).ok_or("This rental's service isn't known.")?;
        let service = text_of(s.get("id"));
        let base = Some(text_of(get(r, "address"))).filter(|a| !a.is_empty()).unwrap_or_else(|| text_of(s.get("baseUrl")));
        let style = match service.as_str() {
            "openrouter" => Style::OpenRouter,
            "gemini" => Style::Gemini,
            _ => Style::Open,
        };
        // Only an address the user typed (another service, a server on their own network) may be plain http or keyless.
        Ok(Remote { name, base, key: d.rent_key(&text_of(Some(&rent::key_env_for(r)))), model, style, extra: Extra { plain: service == "other", usage: true, max_tokens: Some(MAX_REPLY) } })
    }

    /// Rentals.ensureRunning: this rental's machine, started if it isn't running.
    fn ensure(&self, d: &Desk, r: &Value, job: &str, stop: &AtomicBool, emit: &dyn Fn(Value)) -> Result<Run, String> {
        let id = text_of(get(r, "id"));
        {
            let mut h = self.held.lock().unwrap();
            if let Some(run) = h.runs.iter_mut().find(|x| x.id() == id) {
                if run.starting {
                    return Err("Its machine is still starting for another job.".into());
                }
                if !run.jobs.iter().any(|j| j == job) {
                    run.jobs.push(job.to_string());
                }
                return Ok(run.clone());
            }
        }
        let Some(fetch) = d.rent_fetch() else { return Err("This copy of the app has no connection to the internet set up.".into()) };
        let service = text_of(get(r, "service"));
        let key = d.rent_key(&text_of(Some(&rent::key_env_for(r))));
        let minutes = rent::rentals_of_pub(&d.rent_cfg()).and_then(|st| st["caps"]["minutes"].as_f64()).unwrap_or(0.0);
        let hex = |n: usize| crate::agent::live::random_bytes(n).iter().map(|b| format!("{b:02x}")).collect::<String>();
        let run = Run { rental: r.clone(), machine: String::new(), url: String::new(), started_at: d.now(), per_hour: rent::per_hour(r), starting: true, jobs: vec![job.to_string()], idle_since: 0, warned: false, ticked: d.now(), token: hex(24), name: format!("{PREFIX}{id}-{}", hex(3)) };
        self.held.lock().unwrap().runs.push(run.clone());
        let svc = Service { fetch: fetch.as_ref(), key: &key };
        let made = svc.start(r, &run.name, minutes, &run.token, &|t| emit(json!({ "type": "announce", "text": t })));
        let made = match made {
            Ok(m) => m,
            Err(why) => {
                self.held.lock().unwrap().runs.retain(|x| x.id() != id);
                return Err(why);
            }
        };
        // Stopped or removed while the service was still answering: the machine goes at once.
        let started = {
            let mut h = self.held.lock().unwrap();
            h.runs.iter_mut().find(|x| x.name == run.name).map(|x| {
                x.machine = made.id.clone();
                x.url = made.url.clone();
                x.started_at = d.now();
                x.ticked = d.now();
                if let Some(p) = made.per_hour {
                    x.per_hour = p;
                }
                x.clone()
            })
        };
        let Some(run) = started else {
            let gone = Run { machine: made.id, started_at: d.now(), ..run };
            self.end(d, &gone, "you pressed Stop");
            return Err("The rented machine was stopped.".into());
        };
        d.broadcast(json!({ "type": "rent", "action": "start", "rental": name_of(r), "service": service_name(r), "kind": "machine", "machine": run.machine, "minutes": js::num(minutes) }));
        d.rent_log(&format!("started {} {} for {}, timer {} min", service_name(r), run.machine, name_of(r), js::num_text(minutes)));
        self.arm(d);
        match self.wait_up(d, &svc, &service, &run, stop, emit) {
            Ok(url) => {
                let mut h = self.held.lock().unwrap();
                let Some(x) = h.runs.iter_mut().find(|x| x.name == run.name) else { return Err("The rented machine was stopped.".into()) };
                x.url = url;
                x.starting = false;
                let up = x.clone();
                drop(h);
                emit(json!({ "type": "announce", "text": format!("The rented machine is ready ({}). Working on it there now.", service_name(r)) }));
                Ok(up)
            }
            Err(why) => {
                self.stop_run(d, &run.name, "it didn't start");
                Err(why)
            }
        }
    }

    /// Machines.ready: waits until the model answers. The model has to download onto the machine first.
    fn wait_up(&self, d: &Desk, svc: &Service, service: &str, run: &Run, stop: &AtomicBool, emit: &dyn Fn(Value)) -> Result<String, String> {
        let pace = self.pace();
        let t0 = Instant::now();
        let mut told = 0;
        let mut url = run.url.clone();
        while t0.elapsed() < pace.up_limit {
            if stop.load(Ordering::SeqCst) {
                return Err("Stopped.".into());
            }
            if !self.held.lock().unwrap().runs.iter().any(|x| x.name == run.name) {
                return Err("The rented machine was stopped.".into());
            }
            let seen = svc.look(service, &run.machine)?;
            if !seen.is_empty() {
                url = seen;
            }
            if !url.is_empty() {
                let headers = [("Authorization".to_string(), format!("Bearer {}", run.token))];
                if matches!(ask(svc.fetch, "GET", &format!("{url}/models"), &headers, &[], Duration::from_secs(8)), Ok((s, _)) if (200..300).contains(&s)) {
                    return Ok(url);
                }
            }
            let mins = t0.elapsed().as_secs() / 60;
            if mins >= told + 2 {
                told = mins;
                emit(json!({ "type": "announce", "text": format!("Still starting the rented machine ({mins} minutes so far, about {}). The model has to download onto it.", rent::money_text(run.cost(d.now()))) }));
            }
            let next = Instant::now() + pace.look;
            while Instant::now() < next && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50).min(pace.look));
            }
        }
        Err(format!("The rented machine wasn't ready in {} minutes, so it was stopped.", pace.up_limit.as_secs() / 60))
    }

    /// The money for one answer (rental.js chat, after the reply): the service's own figure when it gives one, else
    /// tokens at the list price. A machine's minutes are counted once, when it stops.
    pub fn used(&self, d: &Desk, r: &Value, usage: Option<&Value>, chars: (usize, usize), job: &str, emit: &dyn Fn(Value)) -> f64 {
        let n = |k: &str| usage.and_then(|u| u.get(k)).and_then(Value::as_f64);
        let guessed = usage.is_none();
        let tokens_in = n("prompt_tokens").unwrap_or((chars.0 as f64 / 4.0).ceil());
        let tokens_out = n("completion_tokens").unwrap_or((chars.1 as f64 / 4.0).ceil());
        let machine = kind_of(r) == "machine";
        let usd = if machine { 0.0 } else { n("cost").or_else(|| n("total_cost")).unwrap_or_else(|| estimate(r, tokens_in, tokens_out, 0.0)) };
        self.write(d, json!({ "rental": get(r, "id"), "name": name_of(r), "service": get(r, "service"), "model": get(r, "model"), "tokensIn": js::num(tokens_in), "tokensOut": js::num(tokens_out), "usd": js::num(js::round(usd * 10000.0) / 10000.0), "guessed": guessed, "job": job }));
        let now = d.now();
        let total = if machine { self.held.lock().unwrap().runs.iter().find(|x| get(&x.rental, "id") == get(r, "id")).map_or(0.0, |x| x.cost(now)) } else { usd };
        emit(json!({ "type": "rent", "action": "used", "rental": name_of(r), "usd": rent::money_text(total), "monthUsd": rent::money_text(self.spent(d)), "tokensIn": js::num(tokens_in), "tokensOut": js::num(tokens_out) }));
        self.limits(d);
        usd
    }

    /// What this rental's machine has cost since it started (0 when none runs, or it is paid by the answer).
    pub fn machine_cost(&self, d: &Desk, r: &Value) -> f64 {
        let now = d.now();
        self.held.lock().unwrap().runs.iter().find(|x| get(&x.rental, "id") == get(r, "id")).map_or(0.0, |x| x.cost(now))
    }

    /// A rented Lab job's cost in the spending list (lab_rent_run.rs), so this month's total has it.
    pub(crate) fn note(&self, d: &Desk, row: Value) {
        self.write(d, row);
    }

    /// One more row in the spending list (rentals-ledger.json, the newest 2000 kept).
    fn write(&self, d: &Desk, mut row: Value) {
        let _one = self.ledger.lock().unwrap();
        let file = rent::ledger_dir(&d.rent_cfg()).join("rentals-ledger.json");
        let mut rows = match js::read_json_strict(&file) {
            Some(Value::Array(a)) => a,
            _ => vec![],
        };
        row["at"] = json!(d.now());
        rows.push(row);
        let skip = rows.len().saturating_sub(2000);
        if let Err(e) = crate::forge::write_json(&file, &Value::Array(rows.split_off(skip))) {
            d.rent_log(&format!("the spending list could not be saved: {e}"));
        }
    }

    /// Rentals.turnDone: a job ended; its machine stops soon unless another message uses it.
    pub fn job_done(&self, d: &Desk, job: &str) {
        let now = d.now();
        for run in self.held.lock().unwrap().runs.iter_mut() {
            let n = run.jobs.len();
            run.jobs.retain(|j| j != job);
            if n > 0 && run.jobs.is_empty() {
                run.idle_since = now;
            }
        }
    }

    /// Rentals.armWatch: one thread looks after the machines while there are any.
    fn arm(&self, d: &Desk) {
        if std::mem::replace(&mut self.held.lock().unwrap().watching, true) {
            return;
        }
        let d = d.clone();
        let _ = std::thread::Builder::new().name("rentals".into()).spawn(move || {
            let me = d.rentals();
            loop {
                std::thread::sleep(me.pace().watch);
                me.watch(&d);
                let mut h = me.held.lock().unwrap();
                if h.runs.is_empty() {
                    h.watching = false;
                    return;
                }
            }
        });
    }

    /// Rentals.watch: stops what no job uses, keeps the limits, and says what each machine has cost.
    fn watch(&self, d: &Desk) {
        let (now, idle) = (d.now(), self.pace().idle_ms);
        let done: Vec<String> = self.held.lock().unwrap().runs.iter().filter(|r| r.jobs.is_empty() && !r.starting && now - r.idle_since >= idle).map(|r| r.name.clone()).collect();
        for name in done {
            self.stop_run(d, &name, "the job is done");
        }
        self.limits(d);
        let mut ticks = Vec::new();
        for r in self.held.lock().unwrap().runs.iter_mut().filter(|r| !r.machine.is_empty() && now - r.ticked >= 30_000) {
            r.ticked = now;
            ticks.push(json!({ "type": "rent", "action": "tick", "rental": name_of(&r.rental), "usd": rent::money_text(r.cost(now)), "minutes": js::num(r.minutes(now)) }));
        }
        for t in ticks {
            d.broadcast(t);
        }
    }

    /// Rentals.checkCaps: a machine at its longest run or at a spending limit is stopped; one five minutes from its end
    /// says so once.
    fn limits(&self, d: &Desk) {
        let caps = rent::rentals_of_pub(&d.rent_cfg()).map(|st| st["caps"].clone()).unwrap_or(Value::Null);
        let cap = |k: &str| caps.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let (now, spent) = (d.now(), self.spent(d));
        let runs: Vec<Run> = self.held.lock().unwrap().runs.iter().filter(|r| !r.machine.is_empty()).cloned().collect();
        for r in runs {
            let ran = (now - r.started_at) as f64 / 60000.0;
            if ran >= cap("minutes") {
                self.stop_run(d, &r.name, &format!("it reached the longest run you set ({} minutes)", js::num_text(cap("minutes"))));
            } else if spent >= cap("month") || r.cost(now) >= cap("job") {
                self.stop_run(d, &r.name, "it reached a spending limit");
            } else if ran > cap("minutes") - 5.0 && !r.warned {
                if let Some(x) = self.held.lock().unwrap().runs.iter_mut().find(|x| x.name == r.name) {
                    x.warned = true;
                }
                d.broadcast(json!({ "type": "rent", "action": "warn", "rental": name_of(&r.rental), "text": format!("The rented machine stops in about 5 minutes. The longest run you set is {} minutes.", js::num_text(cap("minutes"))) }));
            }
        }
    }

    /// Rentals.stopRun, by the machine's name. True when it is stopped (or was gone already).
    fn stop_run(&self, d: &Desk, name: &str, why: &str) -> bool {
        let run = {
            let mut h = self.held.lock().unwrap();
            let Some(i) = h.runs.iter().position(|x| x.name == name) else { return true };
            h.runs.remove(i)
        };
        // Still being asked for: `ensure` stops it once its id is known.
        if run.machine.is_empty() {
            return true;
        }
        self.end(d, &run, why)
    }

    fn end(&self, d: &Desk, run: &Run, why: &str) -> bool {
        let r = &run.rental;
        let service = text_of(get(r, "service"));
        let now = d.now();
        let said = self.tell_stop(d, &service, &text_of(Some(&rent::key_env_for(r))), &run.machine);
        let usd = run.cost(now);
        self.write(d, json!({ "rental": get(r, "id"), "name": name_of(r), "service": service, "model": get(r, "model"), "minutes": js::num(run.minutes(now)), "usd": js::num(js::round(usd * 10000.0) / 10000.0), "machine": run.machine }));
        if said.is_err() {
            self.held.lock().unwrap().left.push(json!({ "service": service, "id": run.machine, "name": run.name, "since": run.started_at, "perHour": run.per_hour }));
        }
        d.rent_log(&format!("{} {} {} after {} min ({why}), {}{}", if said.is_ok() { "stopped" } else { "COULD NOT STOP" }, service_name(r), run.machine, js::num_text(run.minutes(now)), rent::money_text(usd), said.as_ref().err().map(|e| format!(": {e}")).unwrap_or_default()));
        d.broadcast(json!({ "type": "rent", "action": "stop", "rental": name_of(r), "service": service_name(r), "minutes": js::num(run.minutes(now)), "usd": rent::money_text(usd), "stopped": said.is_ok(), "why": why, "machine": run.machine }));
        said.is_ok()
    }

    /// The stop call, asked up to three times: a machine left on goes on billing.
    fn tell_stop(&self, d: &Desk, service: &str, key_name: &str, id: &str) -> Result<(), String> {
        let fetch = d.rent_fetch().ok_or("no connection to the internet is set up")?;
        let key = d.rent_key(key_name);
        let svc = Service { fetch: fetch.as_ref(), key: &key };
        let mut r = svc.stop(service, id);
        for wait in [1, 3] {
            if r.is_ok() {
                break;
            }
            std::thread::sleep(self.pace().look.min(Duration::from_secs(wait)));
            r = svc.stop(service, id);
        }
        r
    }

    /// The machine of a rental that is being removed.
    pub fn stop_rental(&self, d: &Desk, id: &str, why: &str) {
        let name = self.held.lock().unwrap().runs.iter().find(|r| r.id() == id).map(|r| r.name.clone());
        if let Some(n) = name {
            self.stop_run(d, &n, why);
        }
    }

    /// Rentals.stopAll: (stopped, could not be stopped), the machines found from before included.
    pub fn stop_all(&self, d: &Desk, why: &str) -> (usize, usize) {
        let (names, left): (Vec<String>, Vec<String>) = {
            let h = self.held.lock().unwrap();
            (h.runs.iter().map(|r| r.name.clone()).collect(), h.left.iter().map(|m| text_of(m.get("id"))).collect())
        };
        let mut out: Vec<bool> = names.iter().map(|n| self.stop_run(d, n, why)).collect();
        out.extend(left.iter().filter_map(|id| self.stop_left(d, id)));
        let ok = out.iter().filter(|x| **x).count();
        (ok, out.len() - ok)
    }

    /// Every machine this app started (the app is closing).
    pub fn stop_running(&self, d: &Desk, why: &str) {
        let names: Vec<String> = self.held.lock().unwrap().runs.iter().map(|r| r.name.clone()).collect();
        for n in names {
            self.stop_run(d, &n, why);
        }
    }

    /// Rentals.findLeftovers: machines with Lightsmith's name, on each service that is on, that this app isn't running.
    pub fn find_left(&self, d: &Desk) {
        let (Some(st), Some(fetch)) = (rent::rentals_of_pub(&d.rent_cfg()), d.rent_fetch()) else { return };
        let mut found = Vec::new();
        for s in rent::services().iter().filter(|s| s["kind"] == "machine" && st["enabled"].get(text_of(s.get("id"))) == Some(&json!(true))) {
            let key = d.rent_key(&text_of(s.get("keyEnv")));
            if key.is_empty() {
                continue;
            }
            let id = text_of(s.get("id"));
            match (Service { fetch: fetch.as_ref(), key: &key }).left(&id) {
                Ok(l) => found.extend(l),
                Err(e) => {
                    d.rent_log(&format!("couldn't list {}: {e}", text_of(s.get("name"))));
                    // Not known to be gone: the ones found before stay on the list.
                    found.extend(self.held.lock().unwrap().left.iter().filter(|m| m["service"] == id.as_str()).cloned());
                }
            }
        }
        {
            let mut h = self.held.lock().unwrap();
            found.retain(|m| !h.runs.iter().any(|r| m["name"] == r.name.as_str()));
            h.left = found.clone();
        }
        if !found.is_empty() {
            d.rent_log(&format!("{} rented machine(s) still running from before", found.len()));
            d.broadcast(json!({ "type": "rent", "action": "leftover", "machines": named(&found) }));
        }
    }

    /// Rentals.stopLeftover. None when it isn't on the list.
    pub fn stop_left(&self, d: &Desk, id: &str) -> Option<bool> {
        let m = self.held.lock().unwrap().left.iter().find(|m| text_of(m.get("id")) == id).cloned()?;
        let service = text_of(m.get("service"));
        let key_name = rent::service_of(m.get("service")).map(|s| text_of(s.get("keyEnv"))).unwrap_or_default();
        match self.tell_stop(d, &service, &key_name, id) {
            Ok(()) => {
                self.held.lock().unwrap().left.retain(|x| text_of(x.get("id")) != id);
                d.rent_log(&format!("stopped leftover {service} {id} (your click)"));
                Some(true)
            }
            Err(e) => {
                d.rent_log(&format!("couldn't stop leftover {service} {id}: {e}"));
                Some(false)
            }
        }
    }

    /// The machines running, for Settings (Rentals.view running).
    pub fn running(&self, now: i64) -> Vec<Value> {
        self.held.lock().unwrap().runs.iter().map(|r| json!({ "rental": r.id(), "machine": r.machine, "kind": "machine", "minutes": js::num(r.minutes(now)), "usd": rent::money_text(r.cost(now)), "starting": r.starting })).collect()
    }

    /// The machines still running from before (Rentals.view leftover).
    pub fn leftover(&self) -> Vec<Value> {
        self.held.lock().unwrap().left.iter().map(|m| {
            let mut m = m.clone();
            m["serviceName"] = rent::service_of(m.get("service")).map_or(m["service"].clone(), |s| s["name"].clone());
            m
        }).collect()
    }
}

fn named(l: &[Value]) -> Vec<Value> {
    l.iter().map(|m| {
        let mut m = m.clone();
        m["service"] = rent::service_of(m.get("service")).map_or(m["service"].clone(), |s| s["name"].clone());
        m
    }).collect()
}

/// brain-prompting.js withLimits: the line about the rented model in its slot, front desk only.
pub fn prompt_line(who: &str, cfg: &Value) -> String {
    match rent::current_rental(cfg) {
        Ok(Some(r)) => format!("\n\nA rented brain is in your Rented brain slot ({}). It costs {who} money, so never use it on your own: when a job is too big for you here (a very long chat or file, or a model that isn't here), or when {who} asks for it, call hire_brain once; the app shows a card and {who} decides. Then stop: don't do the job here as well.", name_of(&r)),
        _ => String::new(),
    }
}

/// The start-up look for machines left running (server.js, 5 seconds after start).
pub fn start_timer(d: &Desk) {
    let d = d.clone();
    let _ = std::thread::Builder::new().name("rentals-left".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        d.rentals().find_left(&d);
    });
}

