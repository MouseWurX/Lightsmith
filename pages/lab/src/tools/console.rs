//! Forge console (Bob's public/lab-console.js and public/lab-console-jobs.js): one window, two sides, and three panels
//! to put on either side: Server (what the inference server prints, every request and reply through the Lab's relay,
//! what scripts print, and commands), Chat (talk to the loaded model) and Set up (sampling settings, and every Lab job
//! as a form). Above it: Load model locally and Open rental (each opens a set-up box), Stop (stops what runs here,
//! never a rental) and End rental (only while a rental is up: deletes only that run's GPU).
//!
//! Rented GPUs cost money: a rental starts only from the purchase card's own button, and ending or taking one over
//! always asks first. Nothing here starts or ends a rental by itself.
use crate::kit::{self, arr, b, n, s, strs, Group, Net, Tool};
use crate::tools::forge::ui;
use egui::{Key, Modifiers, RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Kind, Status};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

pub mod jobs;
use jobs::{Form, Job, Lists, Opts, Ty};

pub const PANELS: [(&str, &str); 3] = [("server", "Server"), ("chat", "Chat"), ("setup", "Set up")];
pub const SIZES: [(&str, &str); 5] = [("even", "Side by side"), ("left", "Left wider"), ("right", "Right wider"), ("leftonly", "Left only"), ("rightonly", "Right only")];

/// Sampling settings: key, label, min, max, step, what it does.
const DIALS: [(&str, &str, f64, f64, f64, &str); 6] = [
    ("temperature", "Temperature", 0.0, 2.0, 0.05, "How adventurous each token is. Low: the same careful answer each time. High: more varied, more mistakes."),
    ("top_p", "Top P", 0.0, 1.0, 0.01, "Only tokens from the most likely share are picked. 0.95 leaves out the long tail of unlikely tokens."),
    ("top_k", "Top K", 0.0, 200.0, 1.0, "Only this many of the likeliest tokens are picked from. 0 means no limit."),
    ("min_p", "Min P", 0.0, 1.0, 0.01, "A token must be at least this likely, compared with the best one, to be picked."),
    ("repeat_penalty", "Repeat penalty", 1.0, 2.0, 0.01, "Above 1, it avoids repeating tokens. 1 is off."),
    ("max_tokens", "Max tokens", 16.0, 32768.0, 16.0, "The most tokens one reply may be. A token is about three quarters of a word."),
];
const TICKS: [(&str, &str, &str); 4] = [
    ("think", "Reasoning before answering", "For models that can reason before they answer. Its reasoning shows folded above the answer."),
    ("showThink", "Show its reasoning", "Off: the reasoning still happens, it just is not shown."),
    ("stream", "Stream the answer", "Off: the answer shows all at once, when it is done."),
    ("toolReplies", "Show replies to tools in the Chat", "When a script or tool asks the model, its reply shows in the Chat too, marked \"to a tool\"."),
];

pub fn default_setup() -> Value {
    json!({ "temperature": 0.7, "top_p": 0.95, "top_k": 40, "min_p": 0.05, "repeat_penalty": 1, "max_tokens": 2048, "seed": -1, "think": false, "showThink": true, "stream": true, "toolReplies": true, "tools": "none", "system": "" })
}

/// How the window is laid out (kept for the session).
#[derive(Clone, Debug, PartialEq)]
pub struct Layout { pub left: String, pub right: String, pub size: String, pub height: f32, pub f_server: bool, pub f_traffic: bool, pub f_scripts: bool }
impl Default for Layout { fn default() -> Self { Layout { left: "server".into(), right: "chat".into(), size: "even".into(), height: 560.0, f_server: true, f_traffic: true, f_scripts: true } } }

#[derive(Clone, Debug, PartialEq)]
pub struct LocalForm { pub brain: String, pub engine: String, pub ctx: f64, pub unload: bool, pub cpu_ok: bool }
impl Default for LocalForm { fn default() -> Self { LocalForm { brain: String::new(), engine: String::new(), ctx: 8192.0, unload: false, cpu_ok: true } } }

#[derive(Clone, Debug, PartialEq)]
pub struct RentForm { pub kind: String, pub brain: String, pub other: String, pub engine: String, pub cards: Option<Vec<String>>, pub ctx: f64, pub slots: f64, pub disk: f64, pub plan: String, pub hours: String, pub dollars: String }
impl Default for RentForm { fn default() -> Self { RentForm { kind: "brain".into(), brain: String::new(), other: String::new(), engine: String::new(), cards: None, ctx: 32768.0, slots: 1.0, disk: 80.0, plan: String::new(), hours: String::new(), dollars: String::new() } } }

/// The lines under a Set up job after Check or Run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobMsg { pub problems: Vec<String>, pub notes: Vec<String>, pub ok: String, pub text: String }

/// A new pipeline being put together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PipeDraft { pub name: String, pub steps: Vec<String>, pub set: String }

pub struct Console {
    /// The last `GET /api/lab/console`.
    pub v: Value,
    pub since: i64,
    pub talk_rev: i64,
    pub talk: Vec<Value>,
    /// The Server panel's lines (`{ seq, ch, text, nl, kind }`), at most 8000.
    pub entries: VecDeque<Value>,
    pub err: String,
    /// "stop" or "end" while that confirmation shows.
    pub ask: String,
    pub layout: Layout,
    pub draft_server: String,
    pub draft_chat: String,
    hist: i64,
    /// "local" or "rental" while that set-up box shows.
    pub dlg: String,
    pub dlg_msg: String,
    pub choices: Value,
    /// The purchase card in the rental box (with `fromSetup` when a Set up job opened it).
    pub card: Value,
    pub local: LocalForm,
    pub rent: RentForm,
    pub setup_draft: Option<Value>,
    setup_at: Option<Instant>,
    setup_sent: Value,
    saved_at: Option<Instant>,
    pub lists: Lists,
    lists_asked: bool,
    pub rentals: Value,
    pub rent_msg: String,
    /// ("take" | "end", pod) while that confirmation shows.
    pub rent_ask: Option<(String, String)>,
    pub pb: PipeDraft,
    pub pb_msg: String,
    pub pipe_msg: HashMap<String, String>,
    pub job_open: String,
    pub job_msg: HashMap<String, JobMsg>,
    pub job_vals: HashMap<String, Form>,
    pub add: (String, String, String),
    held_id: String,
    pub held_body: String,
    out_cache: (u64, String),
    gen: u64,
    polled: Option<Instant>,
    jobs: Vec<Job>,
    focus_server: bool,
}

impl Default for Console {
    fn default() -> Self {
        Console {
            v: Value::Null, since: 0, talk_rev: -1, talk: vec![], entries: VecDeque::new(), err: String::new(), ask: String::new(), layout: Layout::default(),
            draft_server: String::new(), draft_chat: String::new(), hist: -1, dlg: String::new(), dlg_msg: String::new(), choices: Value::Null, card: Value::Null,
            local: LocalForm::default(), rent: RentForm::default(), setup_draft: None, setup_at: None, setup_sent: Value::Null, saved_at: None, lists: Lists::default(), lists_asked: false,
            rentals: Value::Null, rent_msg: String::new(), rent_ask: None, pb: PipeDraft::default(), pb_msg: String::new(), pipe_msg: HashMap::new(),
            job_open: String::new(), job_msg: HashMap::new(), job_vals: HashMap::new(), add: (String::new(), "server".into(), String::new()), held_id: String::new(), held_body: String::new(),
            out_cache: (u64::MAX, String::new()), gen: 0, polled: None, jobs: jobs::all(), focus_server: false,
        }
    }
}

const LISTS: [(&str, &str); 5] = [("L:lab", "/api/lab"), ("L:forge", "/api/lab/forge"), ("L:proto", "/api/lab/protocol"), ("L:pipes", "/api/lab/pipelines"), ("L:steps", "/api/lab/steps")];

impl Console {
    // ---- reading ----
    /// `GET /api/lab/console?since=&talk=`: new Server lines, the chat when it changed, and the state.
    pub fn poll(&mut self, net: &mut Net) {
        if net.busy("view") { return; }
        self.polled = Some(Instant::now());
        net.get("view", &format!("/api/lab/console?since={}&talk={}", self.since, self.talk_rev));
    }
    fn take_view(&mut self, j: Value) {
        let first = j["first"].as_i64().unwrap_or(0);
        if self.since > 0 && first > self.since + 1 { self.entries.clear(); }
        for l in arr(&j, "lines") { self.entries.push_back(l.clone()); }
        while self.entries.len() > 8000 { self.entries.pop_front(); }
        if !arr(&j, "lines").is_empty() { self.gen += 1; }
        self.since = j["next"].as_i64().unwrap_or(self.since);
        if let Some(t) = j.get("talk").and_then(Value::as_array) { self.talk = t.clone(); self.talk_rev = j["talkRev"].as_i64().unwrap_or(self.talk_rev); }
        self.v = j;
        if let Some(d) = &self.setup_draft { self.v["setup"] = d.clone(); }
        let held = self.v["pending"][0]["id"].to_string();
        if held != self.held_id { self.held_id = held; self.held_body = ui::pretty(&self.v["pending"][0]["body"]); }
        self.err.clear();
    }
    /// Reads what Set up's forms pick from (once, and again on Refresh the lists).
    pub fn load_lists(&mut self, net: &mut Net) {
        self.lists_asked = true;
        for (tag, path) in LISTS { if !net.busy(tag) { net.get(tag, path); } }
    }
    fn lists_ready(&self, net: &Net) -> bool { self.lists_asked && LISTS.iter().all(|(t, _)| !net.busy(t)) }

    fn local(&self) -> bool { self.v.get("local") != Some(&Value::Bool(false)) }
    fn can(&self) -> bool { b(&self.v, "allowed") && b(&self.v, "local") }
    fn running(&self) -> bool {
        let v = &self.v;
        !v.is_null() && (v["job"].is_object() || b(v, "replying") || s(&v["server"], "state") == "loading" || !arr(v, "labJobs").is_empty() || b(&v["rental"], "running"))
    }
    fn shown(&self, p: &str) -> bool {
        let l = &self.layout;
        match l.size.as_str() { "leftonly" => l.left == p, "rightonly" => l.right == p, _ => l.left == p || l.right == p }
    }
    /// Brings a panel into view (Bob's `showPanel`).
    pub fn show_panel(&mut self, p: &str) {
        if self.shown(p) { return; }
        if self.layout.size.ends_with("only") { self.layout.size = "even".into(); }
        if self.layout.left != p && self.layout.right != p { if self.layout.right != "server" { self.layout.right = p.into(); } else { self.layout.left = p.into(); } }
    }
    /// Puts a panel on a side; the other side takes the one it had.
    pub fn set_slot(&mut self, side: &str, p: &str) {
        let (mine, other) = if side == "left" { (&mut self.layout.left, &mut self.layout.right) } else { (&mut self.layout.right, &mut self.layout.left) };
        if other == p { *other = mine.clone(); }
        *mine = p.to_string();
    }

    // ---- the actions ----
    fn call(&mut self, net: &mut Net, tag: &str, path: &str, body: Value) { net.post(tag, path, body); }
    pub fn allow(&mut self, net: &mut Net, on: bool) { self.call(net, "act", "/api/lab/console/allow", json!({ "on": on })); }
    pub fn hold(&mut self, net: &mut Net, on: bool) { self.call(net, "act", "/api/lab/console/hold", json!({ "on": on })); }
    pub fn to_job(&mut self, net: &mut Net, on: bool) { self.call(net, "act", "/api/lab/console/tojob", json!({ "on": on })); }
    /// Sends a line from the Server panel or a message from the Chat.
    pub fn send(&mut self, net: &mut Net, side: &str) {
        let text = if side == "chat" { std::mem::take(&mut self.draft_chat) } else { std::mem::take(&mut self.draft_server) };
        if side == "chat" && text.trim().is_empty() { return; }
        if side == "server" { self.hist = -1; }
        self.call(net, "act", "/api/lab/console/send", json!({ "side": side, "text": text }));
    }
    /// `what`: "server" (unload), "reply" (stop the reply) or "all" (Stop).
    pub fn stop(&mut self, net: &mut Net, what: &str) { self.call(net, "act", "/api/lab/console/stop", json!({ "what": what })); }
    /// The Stop button: with a rental running it asks first (Stop never ends a rental).
    pub fn press_stop(&mut self, net: &mut Net) { if b(&self.v["rental"], "running") { self.ask = "stop".into(); } else { self.stop(net, "all"); } }
    /// End rental: always asks first.
    pub fn press_end(&mut self) { self.ask = "end".into(); }
    /// The answer to the Stop or End rental confirmation.
    pub fn answer_ask(&mut self, net: &mut Net, yes: bool) {
        let a = std::mem::take(&mut self.ask);
        if !yes { return; }
        match a.as_str() { "stop" => self.stop(net, "all"), "end" => self.call(net, "act", "/api/lab/console/rental/end", json!({})), _ => {} }
    }
    pub fn new_chat(&mut self, net: &mut Net) { self.talk_rev = -1; self.call(net, "act", "/api/lab/console/newchat", json!({})); }
    pub fn use_bob(&mut self, net: &mut Net, on: bool) { if on { self.dlg.clear(); } self.call(net, "act", "/api/lab/console/usebob", json!({ "on": on })); }
    pub fn clear(&mut self, net: &mut Net) { self.entries.clear(); self.gen += 1; self.call(net, "act", "/api/lab/console/clear", json!({})); }
    /// Sends or drops a held request (with its body as fixed in the box).
    pub fn decide(&mut self, net: &mut Net, send: bool) {
        let id = self.v["pending"][0]["id"].as_f64().unwrap_or(0.0);
        self.call(net, "act", "/api/lab/console/decide", json!({ "id": id, "send": send, "body": self.held_body }));
    }
    pub fn press_button(&mut self, net: &mut Net, i: usize) { self.call(net, "act", "/api/lab/console/button", json!({ "press": i })); }
    pub fn remove_button(&mut self, net: &mut Net, i: usize) { self.call(net, "act", "/api/lab/console/button", json!({ "remove": i })); }
    pub fn add_button(&mut self, net: &mut Net) { let (l, sd, ln) = self.add.clone(); net.post("btn-add", "/api/lab/console/button", json!({ "add": { "label": l, "side": sd, "line": ln } })); }
    /// Puts a button's command in its panel's box, to change before running.
    pub fn edit_button(&mut self, i: usize) {
        let x = self.v["buttons"][i].clone(); if x.is_null() { return; }
        let p = if s(&x, "side") == "chat" { "chat" } else { "server" };
        self.show_panel(p);
        if p == "chat" { self.draft_chat = s(&x, "line").into(); } else { self.draft_server = s(&x, "line").into(); }
    }

    /// Changes one Set up setting; it is saved a moment after the last change.
    pub fn set_setup(&mut self, k: &str, x: Value) {
        let mut d = self.setup_draft.clone().unwrap_or_else(|| if self.v["setup"].is_object() { self.v["setup"].clone() } else { default_setup() });
        d[k] = x;
        self.setup_draft = Some(d);
        self.setup_at = Some(Instant::now());
    }
    /// Saves the setup draft now.
    pub fn save_setup(&mut self, net: &mut Net) {
        let Some(d) = self.setup_draft.clone() else { return };
        self.setup_at = None; self.setup_sent = d.clone();
        net.post("setup", "/api/lab/console/setup", json!({ "setup": d }));
    }
    /// Back to the usual sampling settings.
    pub fn setup_defaults(&mut self, net: &mut Net) { self.setup_draft = None; self.setup_at = None; net.post("setup-defaults", "/api/lab/console/setup", json!({ "setup": default_setup() })); }

    /// Opens the Load model locally or Open rental box, reading its choices.
    pub fn open_dialog(&mut self, net: &mut Net, kind: &str) {
        self.dlg = kind.into(); self.card = Value::Null; self.dlg_msg.clear();
        net.get("choices", "/api/lab/console/choices");
    }
    pub fn close_dialog(&mut self) { self.dlg.clear(); self.card = Value::Null; self.dlg_msg.clear(); }
    /// Loads the picked model here.
    pub fn load_local(&mut self, net: &mut Net) {
        let l = &self.local;
        net.post("load", "/api/lab/console/load", json!({ "brain": l.brain, "engine": l.engine, "ctx": l.ctx, "unload": l.unload, "cpuOk": l.cpu_ok }));
    }
    fn rent_form(&self) -> Value {
        let f = &self.rent;
        if f.kind == "plan" { return json!({ "kind": "plan", "plan": f.plan, "hours": f.hours, "dollars": f.dollars }); }
        json!({ "kind": "brain", "brain": if f.brain == "other" { f.other.trim().to_string() } else { f.brain.clone() }, "engine": f.engine, "cards": f.cards.clone().unwrap_or_default(), "ctx": f.ctx, "slots": f.slots, "disk": f.disk, "hours": f.hours, "dollars": f.dollars })
    }
    /// Shows the purchase card for the rental form. Nothing is rented by this.
    pub fn rental_card(&mut self, net: &mut Net) { net.post("rent-plan", "/api/lab/console/rental/plan", json!({ "form": self.rent_form() })); }
    /// The press on the purchase card: rent the GPU and start, with the caps the card shows.
    pub fn rent_go(&mut self, net: &mut Net) {
        if self.card.is_null() { return; }
        net.post("rent-go", "/api/lab/forge/start", json!({ "id": self.card["id"], "hours": self.card["hours"], "dollars": self.card["dollars"] }));
    }
    /// "Allow the Lab to start Forge runs", ticked on the purchase card; the card is read again.
    pub fn card_allow(&mut self, net: &mut Net, on: bool) { net.post("card-allow", "/api/lab/forge/allow", json!({ "on": on })); }

    // ---- rented GPUs ----
    /// Asks the rental service which Forge GPUs are up (changes nothing).
    pub fn rentals_look(&mut self, net: &mut Net) { self.rent_msg.clear(); self.rent_ask = None; net.post("rentals", "/api/lab/console/rentals", json!({})); }
    pub fn rental_ask(&mut self, kind: &str, pod: &str) { self.rent_ask = Some((kind.into(), pod.into())); }
    /// The answer to Take over or End it.
    pub fn rental_answer(&mut self, net: &mut Net, yes: bool) {
        let Some((kind, pod)) = self.rent_ask.take() else { return };
        if !yes { return; }
        let p = arr(&self.rentals, "pods").iter().find(|x| s(x, "pod") == pod).cloned().unwrap_or(Value::Null);
        if kind == "take" {
            net.post("rent-take", "/api/lab/console/rental/takeover", json!({ "pod": pod, "hours": p["plan"]["hours"], "dollars": p["plan"]["dollars"] }));
        } else {
            net.post(&format!("rent-endpod:{}", pod), "/api/lab/console/rental/endpod", json!({ "pod": pod }));
        }
    }

    // ---- pipelines ----
    pub fn pipe_go(&mut self, net: &mut Net, slug: &str) { net.post(&format!("pipe-go:{}", slug), "/api/lab/pipeline/go", json!({ "slug": slug })); }
    pub fn pipe_skip(&mut self, net: &mut Net, slug: &str, step: f64) { net.post(&format!("pipe-skip:{}", slug), "/api/lab/pipeline/skip", json!({ "slug": slug, "step": step, "skip": true })); }
    /// Saves the new pipeline, or the whole protocol as one (`whole`).
    pub fn pipe_save(&mut self, net: &mut Net, whole: bool) {
        let body = if whole { json!({ "pipeline": self.lists.pipes["protocol"] }) } else {
            let mut first = true;
            let steps: Vec<Value> = self.lists.steps.iter().filter(|x| self.pb.steps.iter().any(|p| p == s(x, "id"))).map(|st| {
                let needs = strs(&st["form"], "needs").iter().any(|x| x == "set");
                let form = if needs { let f = json!({ "set": if first && !self.pb.set.is_empty() { self.pb.set.clone() } else { "@prev".to_string() } }); first = false; f } else { json!({}) };
                json!({ "id": s(st, "id"), "form": form })
            }).collect();
            json!({ "pipeline": { "name": self.pb.name, "steps": steps } })
        };
        net.post(if whole { "pipe-save-whole" } else { "pipe-save" }, "/api/lab/pipeline/save", body);
    }

    // ---- Set up jobs ----
    fn job(&self, id: &str) -> Option<&Job> { self.jobs.iter().find(|j| j.id == id) }
    fn job_val(&self, j: &Job, fd: &jobs::Field) -> Value {
        if let Some(x) = self.job_vals.get(j.id).and_then(|m| m.get(fd.k)) { return x.clone(); }
        if fd.ty == Ty::Url { return json!(s(&self.v, "relay")); }
        jobs::field_default(fd, &self.lists)
    }
    /// A job's whole form, defaults included (Bob's `jobForm`).
    pub fn job_form(&self, id: &str) -> Form {
        let Some(j) = self.job(id) else { return Form::new() };
        j.fields.iter().map(|fd| (fd.k.to_string(), self.job_val(j, fd))).collect()
    }
    /// Sets one field of a job's form.
    pub fn job_set(&mut self, id: &str, k: &str, x: Value) {
        let Some(j) = self.jobs.iter().find(|j| j.id == id) else { return };
        let on_change = j.on_change;
        let mut f = self.job_form(id);
        f.insert(k.into(), x);
        if let Some(c) = on_change { c(k, &mut f, &self.lists); }
        let stored = self.job_vals.entry(id.into()).or_default();
        stored.insert(k.into(), f[k].clone());
        for kk in ["keep", "name"] { if k == "from" { if let Some(x) = f.get(kk) { stored.insert(kk.into(), x.clone()); } } }
        self.job_msg.remove(id);
    }
    /// Check, Run (or save and show the purchase card for a rented run), or the job's other action (`alt`).
    pub fn job_act(&mut self, net: &mut Net, id: &str, mode: &str) {
        let Some(j) = self.job(id) else { return };
        let form = self.job_form(id);
        let req = match mode { "check" => j.check.map(|c| c(&form)), "alt" => j.alt.map(|(_, a)| a(&form)), _ => Some((j.run)(&form)) };
        let Some((path, body)) = req else { return };
        let tag = format!("job-{}:{}", if mode == "check" { "check" } else if mode == "alt" { "alt" } else if j.rented { "save" } else { "run" }, id);
        net.post(&tag, path, body);
    }

    fn job_reply(&mut self, kind: &str, id: &str, r: Result<Value, String>, net: &mut Net) {
        let (title, alt) = self.job(id).map(|j| (j.title, j.alt.map(|a| a.0).unwrap_or(""))).unwrap_or(("", ""));
        let m = match kit::settle(r) {
            Err(e) => JobMsg { problems: vec![e], ..Default::default() },
            Ok(v) => match kind {
                "check" => { let (problems, notes, ok, text) = jobs::check_msg(&v); JobMsg { problems, notes, ok, text } }
                "save" => {
                    let file = s(&v, "file").to_string();
                    net.post("job-card", "/api/lab/forge/card", json!({ "id": file.trim_end_matches(".json") }));
                    JobMsg { ok: format!("Saved as {}. Its purchase card is open.", file), ..Default::default() }
                }
                _ => {
                    if b(&v, "needUnload") {
                        let names = strs(&v, "names");
                        JobMsg { problems: vec![format!("{} is on the GPU. Tick \"Unload the chat model from the GPU first\", then run it again.", if names.is_empty() { "The chat model".to_string() } else { names.join(", ") })], ..Default::default() }
                    } else if !arr(&v, "problems").is_empty() { JobMsg { problems: strs(&v, "problems"), notes: strs(&v, "notes"), ..Default::default() } }
                    else { JobMsg { ok: format!("{}: started. It shows in the Server panel.", if kind == "alt" { alt } else { title }), ..Default::default() } }
                }
            },
        };
        self.job_msg.insert(id.into(), m);
        self.poll(net);
    }

    // ---- drawing ----
    fn head(&self) -> String {
        let v = &self.v;
        if v.is_null() { return "Loading the console...".into(); }
        let sv = &v["server"];
        let state = if b(&v["bob"], "on") { s(v, "target").to_string() } else if s(sv, "state") == "up" { format!("{} on the {}", s(sv, "brain"), s(sv, "where")) } else if s(sv, "state") == "loading" { format!("Loading {}...", s(sv, "brain")) } else if !s(v, "target").is_empty() { s(v, "target").to_string() } else { "No model loaded".into() };
        let mut out = format!("Model: {}", state);
        if v["job"].is_object() { out += &format!(" - Running {}", s(&v["job"], "label")); }
        let lj = strs(v, "labJobs"); if !lj.is_empty() { out += &format!(" - {}", lj.join(", ")); }
        if b(v, "replying") { out += " - Answering"; }
        if v["rental"].is_object() {
            let r = &v["rental"];
            out += &if b(r, "running") { format!(" - Rented GPU: {}{}, caps {} h or ${}", s(r, "plan"), if b(r, "resumed") { " (taken over)" } else { "" }, kit::num_text(&r["hours"]), kit::num_text(&r["dollars"])) } else { " - A rented GPU is still up".into() };
        }
        if b(v, "hold") { out += " - Holding requests"; }
        out
    }

    fn actions_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        let local = self.local();
        ui.horizontal_wrapped(|ui| {
            if ui::primary(ui, "Load model locally", local) { self.open_dialog(net, "local"); }
            if ui::primary(ui, "Open rental", local && !self.v["rental"].is_object()) { self.open_dialog(net, "rental"); }
            if ui::danger(ui, "Stop", local && self.running()) { self.press_stop(net); }
            if self.v["rental"].is_object() && ui::danger(ui, "End rental", local) { self.press_end(); }
        }).response.on_hover_text("Stop stops everything running here: a command, a Lab job, a reply, a model loading. It never ends a rental: the GPU stays up. End rental deletes the rented GPU of this run only. A rental also ends by itself when its run finishes or at a cap.");
        let ask = match self.ask.as_str() {
            "stop" => ui::confirm(ui, "Stop the work, and leave the rented GPU up?", "The Forge stops watching it here, so nothing checks its caps. It costs money until you press End rental.", "Stop, keep the GPU", "Do not stop", false),
            "end" => ui::confirm(ui, "End the rental and delete its GPU for good?", "Whatever has already come home stays. Anything still on the GPU is lost.", "End the rental", "Keep it", true),
            _ => None,
        };
        if let Some(y) = ask { self.answer_ask(net, y); }
    }

    fn dialog_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        if self.dlg.is_empty() { return; }
        kit::card(ui, |ui| { if self.dlg == "local" { self.local_ui(ui, net) } else { self.rental_ui(ui, net) } });
    }

    fn local_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        ui::legend(ui, "Load a model on this computer");
        let c = self.choices.clone();
        if c.is_null() { kit::muted(ui, if net.busy("choices") { "Looking for models and engines..." } else { "" }); kit::error(ui, &self.dlg_msg.clone()); if ui::link(ui, "Cancel") { self.close_dialog(); } return; }
        let engines = arr(&c, "engines");
        if !engines.iter().any(|e| s(e, "id") == self.local.engine && b(e, "found")) { self.local.engine = engines.iter().find(|e| b(e, "found")).map(|e| s(e, "id").to_string()).unwrap_or_default(); }
        let brains = kit::pairs(arr(&c, "brains"));
        ui.horizontal(|ui| { ui.label("Model"); kit::pick(ui, "lc-l-brain", &mut self.local.brain, &brains, if brains.is_empty() { "No models here yet: get one in Settings > Models" } else { "Pick a model" }); });
        ui::legend(ui, "Engine");
        for e in engines {
            let label = if b(e, "found") { ui::plain_words(s(e, "name")) } else { format!("{} (not on this computer: Settings, Engines)", ui::plain_words(s(e, "name"))) };
            ui::radio_on(ui, &mut self.local.engine, s(e, "id"), &label, "", b(e, "found"));
        }
        ui.horizontal(|ui| { ui.label("Context"); ui.add(egui::Slider::new(&mut self.local.ctx, 2048.0..=131072.0).step_by(1024.0).suffix(" tokens")); });
        kit::muted(ui, "How much of the chat it can hold at once. More needs more GPU memory.");
        ui.checkbox(&mut self.local.unload, "Unload the chat model from the GPU first");
        ui.checkbox(&mut self.local.cpu_ok, "If it does not fit on the GPU, use the processor");
        kit::muted(ui, "The Chat, your tools and Lab jobs then use it through the relay, so every request and reply shows in the Server panel.");
        let bob = self.v["bob"].clone();
        ui.horizontal_wrapped(|ui| {
            ui.label(if b(&bob, "ready") { format!("Or use the chat model loaded now: {}. Nothing loads or unloads, and the main chat shares it.", s(&bob, "name")) } else { "Or use the chat model loaded now. Nothing loads or unloads, and the main chat shares it.".to_string() });
            if !b(&bob, "ready") { kit::muted(ui, s(&bob, "why")); }
            if ui::link_on(ui, "Use the chat model", b(&bob, "ready") && self.can()) { self.use_bob(net, true); }
        });
        if !self.can() { kit::muted(ui, "Turn on \"Allow the Lab to run commands here\" first."); }
        kit::error(ui, &self.dlg_msg.clone());
        ui.horizontal(|ui| {
            if ui::primary(ui, "Load it", !self.local.brain.is_empty() && self.can() && !net.busy("load")) { self.load_local(net); }
            if ui::link(ui, "Cancel") { self.close_dialog(); }
        });
    }

    fn rental_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        let c = self.choices["rental"].clone();
        if !self.card.is_null() {
            let card = self.card.clone();
            ui::legend(ui, "Rent a GPU?");
            for x in strs(&card, "summary") { ui.label(x); }
            for x in strs(&card, "notes") { kit::muted(ui, &x); }
            let h = n(&card, "hours");
            ui.label(widgets::strong(&format!("Caps: {} hour{} or ${}, whichever comes first.", kit::num_text(&card["hours"]), if h == 1.0 { "" } else { "s" }, kit::num_text(&card["dollars"])), BODY));
            kit::muted(ui, "The GPU shuts itself down at the cap even if this computer is switched off. The service's bill is the real number.");
            let probs = strs(&card, "problems");
            if probs.iter().any(|p| p.contains("Let the Lab start Forge runs")) {
                let mut on = false;
                if ui.checkbox(&mut on, "Allow the Lab to start Forge runs (each one still needs this press)").changed() { self.card_allow(net, on); }
            }
            for p in &probs { kit::error(ui, p); }
            kit::error(ui, &self.dlg_msg.clone());
            ui.horizontal(|ui| {
                if ui::primary(ui, &format!("Rent it and start (up to ${})", kit::num_text(&card["dollars"])), probs.is_empty() && !net.busy("rent-go")) { self.rent_go(net); }
                if ui::link(ui, if b(&card, "fromSetup") { "Change it in Set up" } else { "Change something" }) { if b(&card, "fromSetup") { self.close_dialog(); } else { self.card = Value::Null; } }
                if ui::link(ui, "Not now") { self.close_dialog(); }
            });
            return;
        }
        ui::legend(ui, "Open a rental");
        if c.is_null() { kit::muted(ui, if net.busy("choices") { "Reading the Forge's plans..." } else { "" }); kit::error(ui, &self.dlg_msg.clone()); if ui::link(ui, "Cancel") { self.close_dialog(); } return; }
        if self.rent.cards.is_none() { self.rent.cards = Some(strs(&c, "usual")); }
        let engines = arr(&c, "engines");
        if !engines.iter().any(|e| s(e, "id") == self.rent.engine) { self.rent.engine = engines.first().map(|e| s(e, "id").to_string()).unwrap_or_else(|| "plain".into()); }
        ui.horizontal(|ui| {
            for (x, l) in [("brain", "A model to chat with and run tools on"), ("plan", "One of the Forge's plans")] {
                if ui.selectable_label(self.rent.kind == x, l).clicked() { self.rent.kind = x.into(); self.dlg_msg.clear(); }
            }
        });
        if self.rent.kind == "plan" {
            let plans: Vec<(String, String)> = arr(&c, "plans").iter().map(|p| (s(p, "id").to_string(), s(p, "id").to_string())).collect();
            ui.horizontal(|ui| { ui.label("Forge plan"); kit::pick(ui, "lc-r-plan", &mut self.rent.plan, &plans, "Pick a plan"); });
            if let Some(p) = arr(&c, "plans").iter().find(|p| s(p, "id") == self.rent.plan) { kit::muted(ui, s(p, "note")); }
        } else {
            let mut items: Vec<(String, String)> = arr(&c, "brains").iter().map(|x| (s(x, "file").to_string(), if s(x, "nickname").is_empty() { if s(x, "name").is_empty() { s(x, "file").to_string() } else { s(x, "name").to_string() } } else { format!("{} ({})", s(x, "nickname"), s(x, "name")) })).collect();
            items.push(("other".into(), "Another one on Hugging Face".into()));
            ui.horizontal(|ui| { ui.label("Model"); kit::pick(ui, "lc-r-brain", &mut self.rent.brain, &items, "Pick a model"); });
            if self.rent.brain == "other" { ui::text(ui, "On Hugging Face", &mut self.rent.other, "hf:owner/repo:file-Q4_K_M.gguf", 400); }
            ui::legend(ui, "Engine on the GPU");
            for e in engines { ui::radio(ui, &mut self.rent.engine, s(e, "id"), &ui::plain_words(s(e, "name")), ""); }
            ui::legend(ui, "GPUs it may rent (it takes the cheapest it finds)");
            let cards: Vec<(String, String)> = strs(&c, "cards").into_iter().map(|g| (g.clone(), g.trim_start_matches("NVIDIA ").to_string())).collect();
            let mut on = self.rent.cards.clone().unwrap_or_default();
            if kit::checks(ui, &cards, &mut on) { self.rent.cards = Some(on); }
            ui.horizontal(|ui| { ui.label("Context"); ui.add(egui::Slider::new(&mut self.rent.ctx, 2048.0..=131072.0).step_by(2048.0).suffix(" tokens")); });
            ui.horizontal(|ui| { ui.label("Parallel slots"); ui.add(egui::Slider::new(&mut self.rent.slots, 1.0..=4.0).step_by(1.0)); });
            ui.horizontal(|ui| { ui.label("Disk on the GPU"); ui.add(egui::Slider::new(&mut self.rent.disk, 40.0..=400.0).step_by(10.0).suffix(" GB")); });
        }
        ui::legend(ui, "Caps (you type them, every time)");
        ui.horizontal(|ui| {
            ui.label("Hours"); ui.add(egui::TextEdit::singleline(&mut self.rent.hours).hint_text("0.25 to 24").desired_width(80.0));
            ui.label("Dollars"); ui.add(egui::TextEdit::singleline(&mut self.rent.dollars).hint_text("0.5 to 500").desired_width(80.0));
        });
        if self.rent.kind == "brain" { kit::muted(ui, "When it is ready, the Chat and your tools use it (its key stays with the Forge), until a cap or End rental."); }
        kit::error(ui, &self.dlg_msg.clone());
        ui.horizontal(|ui| {
            if ui::primary(ui, "Show the purchase card", !net.busy("rent-plan")) { self.rental_card(net); }
            if ui::link(ui, "Cancel") { self.close_dialog(); }
        });
    }

    fn server_text(&mut self) -> &str {
        let key = self.gen ^ ((self.layout.f_server as u64) << 61) ^ ((self.layout.f_traffic as u64) << 62) ^ ((self.layout.f_scripts as u64) << 63);
        if self.out_cache.0 != key {
            let l = &self.layout;
            let shown: Vec<&Value> = self.entries.iter().filter(|e| match s(e, "ch") { "server" => l.f_server, "traffic" => l.f_traffic, _ => l.f_scripts }).collect();
            let from = shown.len().saturating_sub(6000);
            let mut t = String::new();
            for e in &shown[from..] { t.push_str(s(e, "text")); if b(e, "nl") { t.push('\n'); } }
            self.out_cache = (key, t);
        }
        &self.out_cache.1
    }

    fn server_ui(&mut self, ui: &mut Ui, net: &mut Net, h: f32) {
        ui.horizontal_wrapped(|ui| {
            kit::muted(ui, "Show");
            ui.toggle_value(&mut self.layout.f_server, "Server log");
            ui.toggle_value(&mut self.layout.f_traffic, "Requests and replies");
            ui.toggle_value(&mut self.layout.f_scripts, "Scripts");
            let mut hold = b(&self.v, "hold");
            if ui.add_enabled(self.can(), egui::Checkbox::new(&mut hold, "Hold each request")).on_hover_text("Each request a tool sends to the server waits here first. Read it, fix it, then Send it or Drop it.").changed() { self.hold(net, hold); }
            if s(&self.v["server"], "state") == "up" && ui::link(ui, "Unload") { self.stop(net, "server"); }
            if ui::link(ui, "Copy") { let t = self.server_text().to_string(); ui.ctx().copy_text(t); }
        });
        let text = self.server_text().to_string();
        egui::ScrollArea::vertical().id_salt("lc-out").max_height(h).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            let mut t = text.as_str();
            ui.add(egui::TextEdit::multiline(&mut t).code_editor().desired_width(f32::INFINITY));
        });
        let p = self.v["pending"][0].clone();
        if p.is_object() {
            kit::card(ui, |ui| {
                let more = arr(&self.v, "pending").len().saturating_sub(1);
                ui.label(widgets::strong(&format!("Request #{} is held: {} {}{}", kit::num_text(&p["id"]), s(&p, "method"), s(&p, "url"), if more > 0 { format!(" ({} more waiting)", more) } else { String::new() }), BODY));
                ui.horizontal(|ui| {
                    if ui::primary(ui, "Send", true) { self.decide(net, true); }
                    if ui::link(ui, "Drop it") { self.decide(net, false); }
                    kit::muted(ui, "Fix it below if it is wrong, then Send. The tool waits meanwhile.");
                });
                ui.add(egui::TextEdit::multiline(&mut self.held_body).code_editor().desired_rows(4).desired_width(f32::INFINITY));
            });
        }
        let to_job = self.v["job"].is_object() && b(&self.v, "toJob");
        let typed = self.local();
        ui.horizontal(|ui| {
            ui.label(RichText::new(if to_job { "input>" } else { "server>" }).monospace());
            let hint = if to_job { format!("Goes to {} - stop", s(&self.v["job"], "label")) } else { "help - load <model> - health - node <script.mjs>".into() };
            let r = ui.add_enabled(typed, egui::TextEdit::singleline(&mut self.draft_server).hint_text(hint).char_limit(2000).desired_width(ui.available_width() - 80.0).code_editor());
            if std::mem::take(&mut self.focus_server) { r.request_focus(); }
            if r.has_focus() {
                let hist = strs(&self.v["history"], "server");
                let (up, down) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
                if !hist.is_empty() && (up || down) {
                    let mut i = if self.hist < 0 { hist.len() as i64 } else { self.hist };
                    i = if up { (i - 1).max(0) } else { i + 1 };
                    if i >= hist.len() as i64 { self.hist = -1; self.draft_server.clear(); } else { self.hist = i; self.draft_server = hist[i as usize].clone(); }
                }
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (enter || ui::link_on(ui, "Send", typed)) && typed { self.send(net, "server"); self.focus_server = true; }
        });
        if self.v["job"].is_object() {
            let mut on = b(&self.v, "toJob");
            if ui.checkbox(&mut on, "What I type goes to the running command").changed() { self.to_job(net, on); }
        }
    }

    fn turn_ui(&self, ui: &mut Ui, i: usize, t: &Value) {
        match s(t, "who") {
            "you" => { kit::card(ui, |ui| { ui.label(widgets::strong("You", SMALL)); ui.label(s(t, "text")); }); }
            "error" => kit::error(ui, s(t, "text")),
            "note" => kit::muted(ui, s(t, "text")),
            _ => {
                let v = &self.v;
                let name = if b(&v["bob"], "on") { if s(&v["bob"], "name").is_empty() { "The chat model".to_string() } else { s(&v["bob"], "name").to_string() } } else if s(&v["server"], "state") == "up" { s(&v["server"], "brain").to_string() } else if !s(&v["rental"], "door").is_empty() { s(&v["rental"], "door").to_string() } else { "The model".into() };
                kit::card(ui, |ui| {
                    ui.horizontal(|ui| { ui.label(widgets::strong(&name, SMALL)); if !s(t, "to").is_empty() { kit::muted(ui, &format!("to a tool ({})", s(t, "to"))); } });
                    if !s(t, "think").is_empty() && v["setup"]["showThink"] != Value::Bool(false) {
                        ui::fold_open(ui, &format!("lc-think-{}", i), "Reasoning", b(t, "live") && s(t, "text").is_empty(), |ui| { ui.label(s(t, "think")); });
                    }
                    if !s(t, "text").is_empty() { ui.label(s(t, "text")); }
                    for c in arr(t, "calls") {
                        ui.horizontal(|ui| { ui.label(widgets::strong(&format!("Calls {}", if s(c, "name").is_empty() { "a tool" } else { s(c, "name") }), SMALL)); kit::muted(ui, "(not run: you answer for it)"); });
                        kit::mono(ui, &ui::pretty(&c["args"]));
                        if c.get("answer").is_some_and(|x| !x.is_null()) { ui.label(format!("The tool's answer: {}", kit::num_text(&c["answer"]))); }
                        else if arr(v, "waiting").iter().any(|w| *w == c["id"]) { kit::muted(ui, "Type the tool's answer below, and it carries on."); }
                    }
                    if b(t, "live") { badge(ui, Status::Busy, "Answering"); }
                });
            }
        }
    }

    fn chat_ui(&mut self, ui: &mut Ui, net: &mut Net, h: f32) {
        let v = self.v.clone();
        let typed = self.local();
        let wait = !arr(&v, "waiting").is_empty();
        let who = if b(&v["bob"], "on") { s(&v, "target").to_string() } else if s(&v["server"], "state") == "up" { format!("{} on the {}", s(&v["server"], "brain"), s(&v["server"], "where")) } else if s(&v["server"], "state") == "loading" { format!("Loading {}...", s(&v["server"], "brain")) } else if !s(&v, "target").is_empty() { s(&v, "target").to_string() } else { "No model yet".into() };
        ui.horizontal_wrapped(|ui| {
            ui.label(who);
            if b(&v, "replying") && ui::danger(ui, "Stop the reply", true) { self.stop(net, "reply"); }
            if b(&v["bob"], "on") && ui::link(ui, "Stop using the chat model") { self.use_bob(net, false); }
            if ui::link(ui, "New chat") { self.new_chat(net); }
        });
        egui::ScrollArea::vertical().id_salt("lc-chat").max_height(h).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            if !self.talk.is_empty() { for (i, t) in self.talk.iter().enumerate() { self.turn_ui(ui, i, t); } }
            else if s(&v["server"], "state") == "up" || !s(&v, "target").is_empty() { kit::muted(ui, "Say something to start. Its sampling settings are in Set up."); }
            else {
                kit::muted(ui, &format!("No model is loaded yet. Press Load model locally or Open rental above{}.", if b(&v["bob"], "ready") { format!(", or use the chat model loaded now, {}", s(&v["bob"], "name")) } else { String::new() }));
                if b(&v["bob"], "ready") && ui::primary(ui, "Use the chat model", self.can()) { self.use_bob(net, true); }
            }
        });
        let id = egui::Id::new("lc-in-chat");
        let enter = ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        ui.horizontal(|ui| {
            ui.add_enabled(typed, egui::TextEdit::multiline(&mut self.draft_chat).id(id).desired_rows(2).char_limit(20000).desired_width(ui.available_width() - 90.0)
                .hint_text(if wait { "The tool's answer (what it would give back)" } else { "Message the model - Enter sends, Shift+Enter for a new line" }));
            let can = typed && !b(&v, "replying");
            if ui::primary(ui, if wait { "Answer" } else { "Send" }, can) || (enter && can) { self.send(net, "chat"); }
        });
    }

    fn setup_ui(&mut self, ui: &mut Ui, net: &mut Net, h: f32) {
        if !self.lists_asked { self.load_lists(net); }
        ui.horizontal(|ui| {
            kit::muted(ui, "One job at a time here; one rented GPU at a time.");
            if ui::link(ui, "Refresh the lists") { self.load_lists(net); }
        });
        egui::ScrollArea::vertical().id_salt("lc-setup").max_height(h).auto_shrink([false, false]).show(ui, |ui| {
            ui::fold_open(ui, "lc-sec-replies", "Sampling", true, |ui| self.replies_ui(ui, net));
            for (g, title, hint) in jobs::GROUPS {
                ui::fold_open(ui, &format!("lc-sec-{}", g), title, false, |ui| {
                    kit::muted(ui, &format!("{} What it prints shows in the Server panel.", hint));
                    let ids: Vec<&'static str> = self.jobs.iter().filter(|j| j.group == g).map(|j| j.id).collect();
                    for id in ids { self.job_ui(ui, net, id); }
                });
            }
            ui::fold_open(ui, "lc-sec-pipes", "Pipelines", false, |ui| self.pipes_ui(ui, net));
            ui::fold_open(ui, "lc-sec-cards", "Rented GPUs", false, |ui| self.rentals_ui(ui, net));
            ui::fold_open(ui, "lc-sec-more", "More of the Lab", false, |ui| {
                kit::muted(ui, "These are pages to look at more than forms, so they open as their own Lab sub-items. Whatever they run still shows in the Server panel.");
                for (id, l, what) in jobs::LAB_PAGES { ui.horizontal(|ui| { if ui::secondary(ui, l, true) { net.open = Some(id); } kit::muted(ui, what); }); }
            });
            ui::fold_open(ui, "lc-sec-buttons", "Your buttons", false, |ui| self.buttons_ui(ui, net));
        });
    }

    fn replies_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        let sv = self.setup_draft.clone().unwrap_or_else(|| if self.v["setup"].is_object() { self.v["setup"].clone() } else { default_setup() });
        egui::Grid::new("lc-dials").num_columns(2).show(ui, |ui| {
            for (k, label, lo, hi, step, plain) in DIALS {
                ui.label(label).on_hover_text(plain);
                let mut x = sv[k].as_f64().unwrap_or(lo);
                ui.horizontal(|ui| {
                    let a = ui.add(egui::Slider::new(&mut x, lo..=hi).step_by(step).show_value(false)).changed();
                    let c = ui.add(egui::DragValue::new(&mut x).range(lo..=hi).speed(step)).changed();
                    if a || c { self.set_setup(k, json!(x)); }
                });
                ui.end_row();
            }
            ui.label("Seed").on_hover_text("The same seed and the same prompt give the same answer. -1 picks a new one each time.");
            let mut seed = sv["seed"].as_f64().unwrap_or(-1.0);
            if ui.add(egui::DragValue::new(&mut seed).range(-1.0..=4294967295.0).speed(1.0)).changed() { self.set_setup("seed", json!(seed)); }
            ui.end_row();
        });
        for (k, l, plain) in TICKS {
            let mut on = b(&sv, k);
            if ui.checkbox(&mut on, l).on_hover_text(plain).changed() { self.set_setup(k, json!(on)); }
        }
        let tools: Vec<(String, String)> = [("none", "None"), ("practice", "Practice tools (weather, picture, reminder, file search)"), ("bob", "The chat model's own tools")].iter().map(|(a, l)| (a.to_string(), l.to_string())).collect();
        let mut t = if s(&sv, "tools").is_empty() { "none".to_string() } else { s(&sv, "tools").to_string() };
        ui.horizontal(|ui| { ui.label("Tools it is offered").on_hover_text("The Chat shows each tool call it makes and never runs one: you type the tool's answer, and it carries on."); if kit::pick(ui, "lc-tools", &mut t, &tools, "None") { self.set_setup("tools", json!(t)); } });
        let mut sys = s(&sv, "system").to_string();
        if ui::area(ui, "System prompt", &mut sys, "Empty: none, the model's own default", 8000, 3) { self.set_setup("system", json!(sys)); }
        ui.horizontal(|ui| {
            if ui::link(ui, "Back to the usual settings") { self.setup_defaults(net); }
            if self.saved_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) { kit::muted(ui, "Saved"); }
        });
    }

    fn job_ui(&mut self, ui: &mut Ui, net: &mut Net, id: &'static str) {
        let Some(j) = self.job(id) else { return };
        let (title, what, rented, check, alt) = (j.title, j.what, j.rented, j.check.is_some(), j.alt.map(|a| a.0));
        let fields = j.fields.clone();
        let open = self.job_open == id;
        let r = ui.horizontal_wrapped(|ui| { let r = ui.selectable_label(open, widgets::strong(title, BODY)); kit::muted(ui, what); r }).inner;
        if r.clicked() { self.job_open = if open { String::new() } else { id.into() }; }
        if !open { return; }
        kit::card(ui, |ui| {
            let ready = self.lists_ready(net);
            let form = self.job_form(id);
            for fd in fields.iter().filter(|fd| fd.show.is_none_or(|sh| sh(&form))) {
                if let Some(x) = self.field_ui(ui, id, fd, &form, ready) { self.job_set(id, fd.k, x); }
            }
            ui.horizontal(|ui| {
                if check && ui::link(ui, "Check it") { self.job_act(net, id, "check"); }
                if let Some(a) = alt { if ui::link_on(ui, a, self.can()) { self.job_act(net, id, "alt"); } }
                let can = if rented { b(&self.v, "local") } else { self.can() };
                let busy = net.busy(&format!("job-run:{}", id)) || net.busy(&format!("job-save:{}", id));
                if ui::primary(ui, if rented { "Save it and show the purchase card" } else { "Run it here" }, can && !busy) { self.job_act(net, id, "run"); }
            });
            if let Some(m) = self.job_msg.get(id).cloned() {
                ui::lines(ui, &m.problems, &m.notes);
                if !m.ok.is_empty() { ui.label(&m.ok); }
                if !m.text.is_empty() { ui::fold_open(ui, &format!("lc-plan-{}", id), if rented { "The plan" } else { "What it runs" }, false, |ui| ui::pre(ui, &format!("lc-plan-t-{}", id), &m.text, 260.0)); }
            }
        });
    }

    /// One field of a job form. Returns the new value when it changed.
    fn field_ui(&self, ui: &mut Ui, job: &str, fd: &jobs::Field, form: &Form, ready: bool) -> Option<Value> {
        let val = form.get(fd.k).cloned().unwrap_or(Value::Null);
        let idk = format!("lc-j-{}-{}", job, fd.k);
        let label = |ui: &mut Ui| { let r = ui.label(fd.label); if !fd.plain.is_empty() { r.on_hover_text(fd.plain); } };
        let mut out = None;
        let select = |ui: &mut Ui, items: Vec<(String, String)>, empty: &str, out: &mut Option<Value>| {
            ui.horizontal(|ui| { label(ui); let mut v = kit::num_text(&val); if v == "-" { v.clear(); } if kit::pick(ui, &idk, &mut v, &items, empty) { *out = Some(json!(v)); } });
        };
        match fd.ty {
            Ty::Set => {
                let sets = arr(&self.lists.lab, "lessonSets");
                let none = match fd.o { Opts::NoneLabel(t) => t.to_string(), _ => if !ready { "Loading...".into() } else if sets.is_empty() { "No datasets yet".into() } else { "Pick a set".into() } };
                let mut items = vec![(String::new(), none.clone())];
                items.extend(sets.iter().map(|x| (s(x, "id").to_string(), format!("{} ({})", s(x, "name"), kit::num_text(&x["count"])))));
                select(ui, items, &none, &mut out);
            }
            Ty::Brain => {
                let want = match fd.o { Opts::Want(w) => w, _ => "" };
                let bs = jobs::brains_of(&self.lists, want);
                let none = if !ready { "Loading..." } else if bs.is_empty() { if want == "full" { "No full-size models here yet" } else { "No models here yet" } } else { "Pick a model" };
                let mut items = vec![(String::new(), none.to_string())];
                items.extend(bs.iter().map(|x| (s(x, "id").to_string(), format!("{}{}", s(x, "name"), if x["facts"].is_object() { format!(" - {}, {} GB", s(&x["facts"], "fileType"), kit::num_text(&x["facts"]["sizeGB"])) } else { String::new() }))));
                select(ui, items, none, &mut out);
            }
            Ty::Select => { let items = jobs::options(fd, &self.lists); select(ui, items, "", &mut out); }
            Ty::Ticks => {
                label(ui);
                let o = jobs::options(fd, &self.lists);
                if o.is_empty() { kit::muted(ui, if ready { "None here yet." } else { "Loading..." }); }
                let mut on: Vec<String> = val.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                if kit::checks(ui, &o, &mut on) { out = Some(json!(on)); }
            }
            Ty::Tick => { let mut on = val == Value::Bool(true); let r = ui.checkbox(&mut on, fd.label); if !fd.plain.is_empty() { r.clone().on_hover_text(fd.plain); } if r.changed() { out = Some(json!(on)); } }
            Ty::Range | Ty::Number => {
                let (lo, hi, st) = match fd.o { Opts::Span(a, z, st) => (a, z, st), _ => (0.0, 100.0, 1.0) };
                ui.horizontal(|ui| {
                    label(ui);
                    if fd.ty == Ty::Number && val.is_string() {
                        let mut t = val.as_str().unwrap_or("").to_string();
                        if ui.add(egui::TextEdit::singleline(&mut t).desired_width(80.0)).changed() { out = Some(t.trim().parse::<f64>().map(|x| json!(x)).unwrap_or(json!(t))); }
                    } else {
                        let mut x = val.as_f64().or_else(|| val.as_str().and_then(|t| t.parse().ok())).unwrap_or(lo);
                        let c = if fd.ty == Ty::Range { ui.add(egui::Slider::new(&mut x, lo..=hi).step_by(st)).changed() } else { ui.add(egui::DragValue::new(&mut x).range(lo..=hi).speed(st)).changed() };
                        if c { out = Some(json!(x)); }
                    }
                });
            }
            Ty::Textarea => { label(ui); let mut t = val.as_str().unwrap_or("").to_string(); if ui.add(egui::TextEdit::multiline(&mut t).code_editor().desired_rows(3).desired_width(f32::INFINITY)).changed() { out = Some(json!(t)); } }
            Ty::Text | Ty::Url => { ui.horizontal(|ui| { label(ui); let mut t = val.as_str().unwrap_or("").to_string(); if ui.add(egui::TextEdit::singleline(&mut t).char_limit(400).desired_width(300.0)).changed() { out = Some(json!(t)); } }); }
        }
        out
    }

    fn pipes_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        let p = self.lists.pipes.clone();
        if p.is_null() { kit::muted(ui, if self.lists_ready(net) { "Pipelines cannot be read here." } else { "Loading..." }); return; }
        kit::muted(ui, "A step that runs here starts by itself when the one before is done. A rented one waits for its purchase card.");
        let pipes = arr(&p, "pipelines");
        if pipes.is_empty() { kit::muted(ui, "No pipelines yet. Make one below."); }
        for x in pipes {
            let pr = &x["progress"]; let slug = s(x, "slug").to_string();
            let steps = arr(pr, "steps");
            let done = steps.iter().filter(|st| s(st, "state") == "done").count();
            let next = if b(pr, "done") { None } else { pr["next"].as_u64().and_then(|i| steps.get(i as usize)) };
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(s(x, "name"), BODY));
                    kit::muted(ui, &format!("{} of {} done, {}{}{}", done, steps.len(), s(pr, "state"), next.map(|nx| format!(". Next: {}, {}", s(nx, "name"), if s(nx, "on") == "rented" { "on a rented GPU" } else { "here" })).unwrap_or_default(), if n(pr, "cost") > 0.0 { format!(". GPUs so far about ${}", kit::num_text(&pr["cost"])) } else { String::new() }));
                });
                ui.horizontal(|ui| {
                    if ui::primary(ui, if s(pr, "state") == "not started" { "Start it" } else { "Carry on" }, self.can() && !b(pr, "done") && !b(pr, "running")) { self.pipe_go(net, &slug); }
                    if let Some(nx) = next { if ui::link_on(ui, &format!("Skip {}", s(nx, "name")), b(&self.v, "local")) { self.pipe_skip(net, &slug, n(pr, "next")); } }
                });
                if let Some(m) = self.pipe_msg.get(&slug) { ui.label(m); }
            });
        }
        ui::legend(ui, "A new pipeline");
        ui::text(ui, "Name", &mut self.pb.name, "", 60);
        kit::muted(ui, "Its steps, in the protocol's order");
        let steps: Vec<(String, String)> = self.lists.steps.iter().filter(|x| x.get("ready") != Some(&Value::Bool(false)) && !b(x, "planned")).map(|x| (s(x, "id").to_string(), format!("{}{}", ui::plain_words(s(x, "name")), if s(x, "where") == "rented" { " (rented)" } else { "" }))).collect();
        kit::checks(ui, &steps, &mut self.pb.steps);
        let mut sets = vec![(String::new(), "None".to_string())];
        sets.extend(arr(&self.lists.lab, "lessonSets").iter().map(|x| (s(x, "id").to_string(), s(x, "name").to_string())));
        ui.horizontal(|ui| { ui.label("Dataset for the first step that needs one"); kit::pick(ui, "lc-pb-set", &mut self.pb.set, &sets, "None"); });
        ui.horizontal(|ui| {
            let local = b(&self.v, "local");
            if ui::primary(ui, "Save the pipeline", local) { self.pipe_save(net, false); }
            if ui::link_on(ui, "Save the whole protocol as one", local) { self.pipe_save(net, true); }
        });
        if !self.pb_msg.is_empty() { ui.label(&self.pb_msg); }
    }

    fn rentals_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        kit::muted(ui, "GPUs rented by the Forge, from here or from a Forge window. Looking asks the rental service and changes nothing.");
        let r = self.rentals.clone();
        if n(&r, "watching") > 0.0 { kit::error(ui, &format!("A Forge window wrote to its log {} seconds ago, so it may still be watching a GPU. Close that window (Ctrl+C there leaves the GPU up) before you take its GPU over.", kit::num_text(&r["watching"]))); }
        if ui::primary(ui, "Look for rented GPUs", self.can() && !net.busy("rentals")) { self.rentals_look(net); }
        kit::error(ui, &self.rent_msg.clone());
        if r.is_null() { return; }
        let pods = arr(&r, "pods");
        if pods.is_empty() { kit::muted(ui, "No Forge GPUs are up on the rental service."); }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
        for p in pods {
            let pod = s(p, "pod").to_string();
            kit::card(ui, |ui| {
                let ago = if n(p, "started") > 0.0 { let m = ((now - n(p, "started")) / 60000.0).round(); if m < 90.0 { format!(", rented {} min ago", m) } else { format!(", rented {} h ago", (m / 60.0).round()) } } else { String::new() };
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong(if s(p, "run").is_empty() { &pod } else { s(p, "run") }, BODY));
                    kit::muted(ui, &format!("{}, ${} an hour, {}{}{}", if s(p, "gpu").is_empty() { "a GPU" } else { s(p, "gpu") }, kit::num_text(&p["perHour"]), kit::num_text(&p["status"]).to_lowercase(), ago,
                        if p["plan"].is_object() { format!(". Its plan's caps: {} h or ${}", kit::num_text(&p["plan"]["hours"]), kit::num_text(&p["plan"]["dollars"])) } else { String::new() }));
                });
                if !s(p, "why").is_empty() { kit::muted(ui, s(p, "why")); }
                ui.horizontal(|ui| {
                    if b(p, "canTake") && ui::primary(ui, "Take over", self.can()) { self.rental_ask("take", &pod); }
                    if !b(p, "ours") && ui::danger(ui, "End it", self.can()) { self.rental_ask("end", &pod); }
                });
                if let Some((kind, which)) = self.rent_ask.clone() {
                    if which == pod {
                        let a = if kind == "take" {
                            ui::confirm(ui, &format!("Take over {}?", s(p, "run")), &format!("The Forge watches it from here: its log shows in the Server panel, Stop and End rental work on it, and its caps ({} h or ${}, counted from when it was rented) are watched again. Nothing new is rented.", kit::num_text(&p["plan"]["hours"]), kit::num_text(&p["plan"]["dollars"])), "Take it over", "Not now", false)
                        } else {
                            ui::confirm(ui, &format!("End {} and delete its GPU for good?", if s(p, "run").is_empty() { &pod } else { s(p, "run") }), "The Forge saves what it can from it first. Anything still on the GPU after that is lost.", "End it", "Keep it", true)
                        };
                        if let Some(y) = a { self.rental_answer(net, y); }
                    }
                }
            });
        }
    }

    fn buttons_ui(&mut self, ui: &mut Ui, net: &mut Net) {
        let bs = arr(&self.v, "buttons").to_vec();
        if bs.is_empty() { kit::muted(ui, "No buttons yet. A button runs one command, or says one thing in the Chat, with one press. They show above the window."); }
        for (i, x) in bs.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(s(x, "label"), BODY));
                kit::muted(ui, if s(x, "side") == "chat" { "Chat:" } else { "Server:" });
                kit::mono(ui, s(x, "line"));
                if ui::link(ui, "Edit") { self.edit_button(i); }
                if ui::link(ui, "Remove") { self.remove_button(net, i); }
            });
        }
        ui::text(ui, "Name", &mut self.add.0, "Tool check", 30);
        let sides = vec![("server".to_string(), "Server".to_string()), ("chat".to_string(), "Chat".to_string())];
        ui.horizontal(|ui| { ui.label("Goes to"); kit::pick(ui, "lc-add-side", &mut self.add.1, &sides, "Server"); });
        ui::text(ui, "Command or words", &mut self.add.2, "node tool-pick.mjs --url {url}", 1000);
        if ui::primary(ui, "Add the button", b(&self.v, "local") && !net.busy("btn-add")) { self.add_button(net); }
    }

    fn panel_ui(&mut self, ui: &mut Ui, net: &mut Net, side: &str, h: f32) {
        let p = if side == "left" { self.layout.left.clone() } else { self.layout.right.clone() };
        ui.horizontal(|ui| {
            for (id, l) in PANELS { if ui.selectable_label(p == id, l).clicked() { self.set_slot(side, id); } }
            let only = format!("{}only", side);
            if ui::link(ui, if self.layout.size == only { "Show both sides" } else { "Just this side" }) { self.layout.size = if self.layout.size == only { "even".into() } else { only }; }
        });
        match p.as_str() { "server" => self.server_ui(ui, net, h), "chat" => self.chat_ui(ui, net, h), _ => self.setup_ui(ui, net, h) }
    }
}

impl Tool for Console {
    fn id(&self) -> &'static str { "console" }
    fn title(&self) -> &'static str { "Forge console" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "code" }

    fn load(&mut self, net: &mut Net) { self.poll(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        if let Some((kind, id)) = tag.strip_prefix("job-").and_then(|x| x.split_once(':')) {
            let id = id.to_string();
            self.job_reply(kind, &id, r, net);
            if kind != "check" { net.reload_lab = true; }
            return;
        }
        if let Some((_, path)) = LISTS.iter().find(|(t, _)| *t == tag) {
            let v = r.ok().filter(|v| kit::why(v).is_none()).unwrap_or(Value::Null);
            match *path { "/api/lab" => self.lists.lab = v, "/api/lab/forge" => self.lists.forge = v, "/api/lab/protocol" => self.lists.proto = v, "/api/lab/pipelines" => self.lists.pipes = v, _ => self.lists.steps = arr(&v, "steps").to_vec() }
            return;
        }
        if let Some(slug) = tag.strip_prefix("pipe-go:") {
            let m = match kit::settle(r) { Ok(v) => if s(&v, "message").is_empty() { if b(&v, "started") { "Started.".into() } else { String::new() } } else { s(&v, "message").to_string() }, Err(e) => e };
            self.pipe_msg.insert(slug.into(), m);
            net.get("L:pipes", "/api/lab/pipelines"); self.poll(net); net.reload_lab = true; return;
        }
        if let Some(slug) = tag.strip_prefix("pipe-skip:") {
            let m = match kit::settle(r) { Ok(_) => "Skipped.".to_string(), Err(e) => e };
            self.pipe_msg.insert(slug.into(), m);
            net.get("L:pipes", "/api/lab/pipelines"); self.poll(net); return;
        }
        if let Some(pod) = tag.strip_prefix("rent-endpod:") {
            match kit::settle(r) { Ok(_) => { if let Some(a) = self.rentals.get_mut("pods").and_then(Value::as_array_mut) { a.retain(|x| s(x, "pod") != pod); } } Err(e) => self.rent_msg = e }
            self.poll(net); return;
        }
        match tag {
            "view" => match kit::settle(r) { Ok(v) => self.take_view(v), Err(e) => self.err = e },
            "act" => { if let Err(e) = kit::settle(r) { self.err = e; } self.poll(net); }
            "btn-add" => { match kit::settle(r) { Ok(_) => { self.add = (String::new(), "server".into(), String::new()); self.err.clear(); } Err(e) => self.err = e } self.poll(net); }
            "setup" => match kit::settle(r) {
                Ok(v) => { if self.setup_draft.as_ref() == Some(&self.setup_sent) { self.setup_draft = None; } if !self.v.is_null() { self.v["setup"] = v["setup"].clone(); } self.saved_at = Some(Instant::now()); }
                Err(e) => self.err = e,
            },
            "setup-defaults" => match kit::settle(r) { Ok(v) => { if !self.v.is_null() { self.v["setup"] = v["setup"].clone(); } } Err(e) => self.err = e },
            "choices" => match kit::settle(r) {
                Ok(c) => {
                    self.choices = c;
                    if self.dlg == "local" {
                        let bs = arr(&self.choices, "brains");
                        if self.local.brain.is_empty() && bs.len() == 1 { self.local.brain = s(&bs[0], "id").to_string(); }
                        if n(&self.v["setup"], "ctx") > 0.0 { self.local.ctx = n(&self.v["setup"], "ctx"); }
                    }
                }
                Err(e) => self.dlg_msg = e,
            },
            "load" => { match kit::settle(r) { Ok(_) => self.close_dialog(), Err(e) => self.dlg_msg = e } self.poll(net); }
            "rent-plan" => match kit::settle(r) {
                Ok(v) => { let p = strs(&v, "problems"); if !p.is_empty() { self.dlg_msg = p.join(" "); } else { let mut c = v["card"].clone(); c["summary"] = v["summary"].clone(); c["notes"] = v["notes"].clone(); self.card = c; self.dlg_msg.clear(); } }
                Err(e) => self.dlg_msg = e,
            },
            "rent-go" => { match kit::settle(r) { Ok(_) => { self.close_dialog(); self.show_panel("server"); } Err(e) => self.dlg_msg = e } self.poll(net); net.reload_lab = true; }
            "card-allow" => match kit::settle(r) {
                Ok(_) => if b(&self.card, "fromSetup") { net.post("card-refresh", "/api/lab/forge/card", json!({ "id": self.card["id"] })); } else { net.post("card-replan", "/api/lab/console/rental/plan", json!({ "form": self.rent_form() })); },
                Err(e) => self.dlg_msg = e,
            },
            "card-refresh" => match kit::settle(r) { Ok(c) => self.card["problems"] = c["problems"].clone(), Err(e) => self.dlg_msg = e },
            "card-replan" => match kit::settle(r) { Ok(v) => if v["card"].is_object() { let mut c = v["card"].clone(); c["summary"] = v["summary"].clone(); c["notes"] = v["notes"].clone(); self.card = c; }, Err(e) => self.dlg_msg = e },
            "job-card" => match kit::settle(r) {
                Ok(c) => {
                    let mut summary = vec![format!("Run: {}", s(&c, "id"))];
                    for x in arr(&c, "brains") { summary.push(format!("{}: keeps {} experts a layer, up to {} h", if s(x, "nickname").is_empty() { s(x, "name") } else { s(x, "nickname") }, kit::num_text(&x["keep"]), kit::num_text(&x["hours"]))); }
                    summary.push(format!("Quantized files: {}", if s(&c, "quants").is_empty() { "Q4_K_M".to_string() } else { kit::num_text(&c["quants"]) }));
                    let cards = strs(&c, "cards"); if !cards.is_empty() { summary.push(format!("GPUs it may rent: {}", cards.join(", "))); }
                    if n(&c, "volume") > 0.0 { summary.push(format!("A {} GB network volume, kept between runs", kit::num_text(&c["volume"]))); }
                    let mut card = c; card["summary"] = json!(summary); card["notes"] = json!([]); card["fromSetup"] = json!(true);
                    self.card = card; self.dlg = "rental".into(); self.dlg_msg.clear();
                    if self.choices.is_null() { net.get("choices", "/api/lab/console/choices"); }
                }
                Err(e) => self.err = e,
            },
            "rentals" => { match kit::settle(r) { Ok(v) => self.rentals = v, Err(e) => self.rent_msg = e } self.poll(net); }
            "rent-take" => { match kit::settle(r) { Ok(_) => { self.rentals = Value::Null; self.show_panel("server"); } Err(e) => self.rent_msg = e } self.poll(net); net.reload_lab = true; }
            "pipe-save" | "pipe-save-whole" => {
                match kit::settle(r) {
                    Ok(v) => { let p = strs(&v, "problems"); if p.is_empty() { self.pb_msg = format!("Saved: {}.", s(&v, "slug")); if tag == "pipe-save" { self.pb = PipeDraft::default(); } } else { self.pb_msg = p.join(" "); } }
                    Err(e) => self.pb_msg = e,
                }
                net.get("L:pipes", "/api/lab/pipelines"); self.poll(net);
            }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        // Read again every 0.7 s while something runs or a request is held, else every 2.5 s, only while showing.
        let quick = self.running() || !arr(&self.v, "pending").is_empty();
        let every = Duration::from_millis(if quick { 700 } else { 2500 });
        if self.polled.is_none_or(|t| t.elapsed() >= every) { self.poll(net); }
        ui.ctx().request_repaint_after(every);
        if let Some(t) = self.setup_at {
            let wait = Duration::from_millis(400);
            if t.elapsed() >= wait && !net.busy("setup") { self.save_setup(net); } else { ui.ctx().request_repaint_after(wait); }
        }
        kit::title(ui, "Forge console", "Everything the Forge and the Lab run, live: the inference server, the chat with the loaded model, and every Lab job as a form.");
        ui.horizontal_wrapped(|ui| { badge(ui, if self.running() { Status::Busy } else { Status::Off }, if self.running() { "Running" } else { "Idle" }); ui.label(self.head()); });
        self.actions_ui(ui, net);
        if self.local() {
            let mut on = b(&self.v, "allowed");
            widgets::setting_row(ui, "Allow the Lab to run commands here", "Scripts from the model-lab folder, a model loaded here, the Chat, and Lab jobs. Renting is the purchase card's job, never this.", |ui| {
                if widgets::switch(ui, &mut on).changed() { self.allow(net, on); }
            });
        } else { kit::muted(ui, "You can watch from this device. Things only run on the computer the brain runs on."); }
        let quick_buttons = arr(&self.v, "buttons").to_vec();
        if !quick_buttons.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (i, x) in quick_buttons.iter().enumerate() {
                    if ui.add_enabled(self.can(), egui::Button::new(s(x, "label"))).on_hover_text(format!("{}: {}", if s(x, "side") == "chat" { "Chat" } else { "Server" }, s(x, "line"))).clicked() { self.press_button(net, i); }
                }
            });
        }
        self.dialog_ui(ui, net);
        ui.horizontal_wrapped(|ui| {
            kit::muted(ui, "Layout");
            for (id, l) in SIZES { if ui.selectable_label(self.layout.size == id, l).clicked() { self.layout.size = id.into(); } }
            if widgets::button(ui, Kind::Ghost, None, "Shorter").clicked() { self.layout.height = (self.layout.height - 160.0).max(300.0); }
            if widgets::button(ui, Kind::Ghost, None, "Taller").clicked() { self.layout.height = (self.layout.height + 160.0).min(1400.0); }
            if widgets::button(ui, Kind::Ghost, None, "Clear the Server view").clicked() { self.clear(net); }
        });
        let h = self.layout.height;
        let size = self.layout.size.clone();
        let w = ui.available_width();
        match size.as_str() {
            "leftonly" => self.panel_ui(ui, net, "left", h),
            "rightonly" => self.panel_ui(ui, net, "right", h),
            _ => {
                let lw = match size.as_str() { "left" => 0.62, "right" => 0.38, _ => 0.5 } * (w - SPACE[2]);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(egui::vec2(lw, h + 120.0), egui::Layout::top_down(egui::Align::Min), |ui| { ui.set_width(lw); kit::card(ui, |ui| self.panel_ui(ui, net, "left", h)); });
                    let rw = ui.available_width();
                    ui.allocate_ui_with_layout(egui::vec2(rw, h + 120.0), egui::Layout::top_down(egui::Align::Min), |ui| { ui.set_width(rw); kit::card(ui, |ui| self.panel_ui(ui, net, "right", h)); });
                });
            }
        }
        kit::error(ui, &self.err.clone());
    }
}
