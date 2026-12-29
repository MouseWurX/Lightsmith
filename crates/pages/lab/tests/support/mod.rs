//! A fake brain for Lab tests: a tiny HTTP server on 127.0.0.1 that answers each route with canned JSON and records
//! every request, plus a harness that draws the Lab page headless and delivers replies. Never the real computer.
#![allow(dead_code)]
use lightsmith_page_lab::LabPage;
use lightsmith_shell::{Brain, Ctx, Page, Reply};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Req { pub method: String, pub path: String, pub body: Value }

#[derive(Clone, Default)]
pub struct FakeBrain {
    /// "GET /api/lab" -> answer. A route without an answer gets `{}`; "!" + status text in `fail` gives that error.
    routes: Arc<Mutex<HashMap<String, (u16, Value)>>>,
    log: Arc<Mutex<Vec<Req>>>,
    pub port: u16,
}

impl FakeBrain {
    pub fn start() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut me = FakeBrain::default();
        me.port = l.local_addr().unwrap().port();
        let (routes, log) = (me.routes.clone(), me.log.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let (routes, log) = (routes.clone(), log.clone());
                std::thread::spawn(move || {
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let mut line = String::new();
                    if r.read_line(&mut line).is_err() { return; }
                    let mut it = line.split_whitespace();
                    let (method, path) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
                    let mut len = 0usize;
                    loop {
                        let mut h = String::new();
                        if r.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() { break; }
                        let lower = h.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); }
                    }
                    let mut buf = vec![0u8; len];
                    let _ = r.read_exact(&mut buf);
                    let body = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                    let bare = path.split('?').next().unwrap_or("").to_string();
                    log.lock().unwrap().push(Req { method: method.clone(), path: path.clone(), body });
                    let (code, ans) = routes.lock().unwrap().get(&format!("{} {}", method, bare)).cloned().unwrap_or((200, json!({})));
                    let text = ans.to_string();
                    let _ = write!(s, "HTTP/1.1 {} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", code, text.len(), text);
                });
            }
        });
        me
    }
    /// Answers `method path` (no query) with `v`.
    pub fn on(&self, method: &str, path: &str, v: Value) -> &Self { self.routes.lock().unwrap().insert(format!("{} {}", method, path), (200, v)); self }
    /// Answers `method path` with an HTTP error carrying `{ error }`.
    pub fn fail(&self, method: &str, path: &str, code: u16, error: &str) -> &Self { self.routes.lock().unwrap().insert(format!("{} {}", method, path), (code, json!({ "error": error }))); self }
    pub fn log(&self) -> Vec<Req> { self.log.lock().unwrap().clone() }
    pub fn calls(&self, method: &str, path: &str) -> Vec<Req> { self.log().into_iter().filter(|r| r.method == method && r.path.split('?').next() == Some(path)).collect() }
    pub fn clear(&self) { self.log.lock().unwrap().clear(); }
}

/// A minimal `/api/lab` view with two brains, one run, and the Lab on.
pub fn lab_view() -> Value {
    json!({
        "on": true, "mode": "pro", "lessons": true, "cardGB": 16, "busy": false,
        "brains": [ { "id": "qwen-35b", "name": "Qwen3.6 35B-A3B", "family": "qwen", "facts": { "arch": "qwen3moe", "experts": 128, "used": 8, "layers": 40, "sizeGB": 20.1 }, "cuts": [], "fit": "fits" },
                    { "id": "qwen-4b", "name": "Qwen3.5 4B", "family": "qwen", "facts": { "arch": "qwen3", "layers": 36, "sizeGB": 2.5 }, "cuts": [], "fit": "fits" } ],
        "runs": [ { "id": "r1", "kind": "make", "name": "Qwen 4B Q4", "state": "done", "stepLabel": "Test", "progress": 1, "notes": ["Made in 4 min."], "steps": [] } ],
        "recipes": [], "made": [], "types": ["Q4_K_M", "Q5_K_M", "Q8_0"], "lessonSkills": [ { "id": "tools", "label": "Tools" }, { "id": "coding", "label": "Coding" } ],
        "lessonSets": [], "packs": [ { "id": "quiz", "label": "General knowledge" }, { "id": "code", "label": "Coding" } ], "myPacks": [],
        "pro": { "gen": { "temperature": 0.6 } }, "scores": {}, "classes": [], "ladders": [], "ladderSteps": [], "queue": { "paused": false, "items": [] },
        "recheck": { "on": false, "last": null }, "scans": [], "engine": { "found": true }, "hardware": "16 GB card"
    })
}

pub struct Harness {
    pub ctx: egui::Context,
    pub cx: Ctx,
    pub rx: Receiver<Reply>,
    pub page: LabPage,
    pub brain: FakeBrain,
}

impl Harness {
    /// A Lab page wired to a fake brain that already answers `/api/lab` with [`lab_view`].
    pub fn new() -> Self {
        let brain = FakeBrain::start();
        brain.on("GET", "/api/lab", lab_view());
        let ctx = egui::Context::default();
        lightsmith_ui::install(&ctx, lightsmith_ui::tokens::Theme::dark());
        let (mut cx, rx) = Ctx::new(Brain::new(brain.port), || {});
        let mut page = LabPage::new();
        page.start(&mut cx);
        let mut h = Harness { ctx, cx, rx, page, brain };
        h.settle();
        h
    }

    /// Draws one frame of the page.
    pub fn frame(&mut self) {
        let (page, cx) = (&mut self.page, &mut self.cx);
        let _ = self.ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180.0, 780.0))), ..Default::default() }, |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx));
        });
    }

    /// Draws one frame the way the window does while the Lab is in front: the tool list in the rail (`side_menu`),
    /// then the page beside it.
    pub fn frame_rail(&mut self) {
        let (page, cx) = (&mut self.page, &mut self.cx);
        let _ = self.ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() }, |ui| {
            egui::Panel::left("rail").exact_size(308.0).show_inside(ui, |ui| page.side_menu(ui, cx));
            egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx));
        });
    }

    /// Delivers replies until no call is in flight (or 5 s pass), drawing a frame after each.
    pub fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            while let Ok(r) = self.rx.try_recv() { self.page.on_reply(r, &mut self.cx); }
            if self.page.in_flight() == 0 {
                std::thread::sleep(Duration::from_millis(20));
                while let Ok(r) = self.rx.try_recv() { self.page.on_reply(r, &mut self.cx); }
                if self.page.in_flight() == 0 { break; }
            }
            if Instant::now() > end { panic!("calls still in flight after 5 s"); }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.frame();
    }

    /// Opens a tool, draws it, waits for its first calls, and draws again.
    pub fn open(&mut self, id: &str) {
        self.page.open(id, &mut self.cx);
        self.frame(); self.settle(); self.frame();
        assert_eq!(self.page.front(), id);
    }

    /// Sends a brain event to the page.
    pub fn event(&mut self, ev: Value) { self.page.on_event(&ev, &mut self.cx); self.settle(); }
}

/// One tool on its own, wired to a fake brain, for tests that press its buttons by calling its methods.
/// `lab` is the `/api/lab` view handed to `show` (defaults to [`lab_view`]).
pub struct ToolHarness<T: lightsmith_page_lab::kit::Tool> {
    pub ctx: egui::Context,
    pub cx: Ctx,
    pub rx: Receiver<Reply>,
    pub tool: T,
    pub pending: std::collections::HashSet<String>,
    pub lab: Value,
    pub brain: FakeBrain,
}

impl<T: lightsmith_page_lab::kit::Tool> ToolHarness<T> {
    /// Set routes on the returned harness's `brain` before calling `load`.
    pub fn new(tool: T) -> Self {
        let brain = FakeBrain::start();
        let ctx = egui::Context::default();
        lightsmith_ui::install(&ctx, lightsmith_ui::tokens::Theme::dark());
        let (cx, rx) = Ctx::new(Brain::new(brain.port), || {});
        ToolHarness { ctx, cx, rx, tool, pending: Default::default(), lab: lab_view(), brain }
    }
    /// Runs `f` with the tool and a `Net` (to call the tool's own methods, as a button press would), then settles.
    pub fn with<R>(&mut self, f: impl FnOnce(&mut T, &mut lightsmith_page_lab::kit::Net) -> R) -> R {
        let id = self.tool.id();
        let mut net = lightsmith_page_lab::kit::Net::new(&mut self.cx, id, &mut self.pending);
        let r = f(&mut self.tool, &mut net);
        self.settle();
        r
    }
    pub fn load(&mut self) { self.with(|t, n| t.load(n)); }
    pub fn event(&mut self, ev: Value) { self.with(|t, n| t.event(&ev, n)); }
    /// Draws the tool once.
    pub fn frame(&mut self) {
        let (tool, cx, pending, lab) = (&mut self.tool, &mut self.cx, &mut self.pending, &self.lab);
        let id = tool.id();
        let _ = self.ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(980.0, 780.0))), ..Default::default() }, |ui| {
            let mut net = lightsmith_page_lab::kit::Net::new(cx, id, pending);
            egui::CentralPanel::default().show_inside(ui, |ui| tool.show(ui, &mut net, lab));
        });
    }
    /// Delivers replies to the tool until none is in flight (or 5 s pass).
    pub fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            while let Ok(r) = self.rx.try_recv() { self.deliver(r); }
            if self.pending.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
                while let Ok(r) = self.rx.try_recv() { self.deliver(r); }
                if self.pending.is_empty() { break; }
            }
            if Instant::now() > end { panic!("calls still in flight after 5 s: {:?}", self.pending); }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn deliver(&mut self, r: Reply) {
        self.pending.remove(&r.tag);
        let tag = r.tag.split_once(lightsmith_page_lab::kit::SEP).map(|(_, t)| t.to_string()).unwrap_or_default();
        let id = self.tool.id();
        let mut net = lightsmith_page_lab::kit::Net::new(&mut self.cx, id, &mut self.pending);
        self.tool.reply(&tag, r.result, &mut net);
    }
}

/// `/api/improve` as the brain answers it: a stack with every state, a trained add-on in use, one skill with saved versions.
pub fn improve_view(running: bool) -> Value {
    json!({
        "model": "qwen-4b", "skillsOn": true, "queue": true, "problem": "", "folder": "/home/improve", "day": 1,
        "days": ["Sat, Dec 26", "Sun, Dec 27", "Mon, Dec 28", "Tue, Dec 29", "Wed, Dec 30", "Thu, Dec 31", "Fri, Jan 1"],
        "stack": [
            { "kind": "check", "title": "First checks", "state": "done", "says": "Skills off against on, practice: 251 of 400 answers right before, 270 after. Fixed 24, broke 11 of 200 questions. Change +5 points (95% range 0 to +10). Luck alone gives one this big 4 in 100 times. Hidden test: uncertain." },
            { "kind": "point", "point": "order", "skill": "chat", "title": "Order", "state": "lessons", "says": "17 of 40 answers right. No edit helped in 3 tries, so it needs lessons." },
            { "kind": "point", "point": "sums", "skill": "chat", "title": "Sums", "state": "waiting", "says": "A better version goes into use with the next new chat." },
            { "kind": "point", "point": "search", "skill": "chat", "title": "Search", "state": "next", "says": "25 of 40 answers right. 1 of 3 edits tried." },
            { "kind": "point", "point": "language", "skill": "chat", "title": "Language", "state": "out", "says": "Left out." },
            { "kind": "point", "point": "remember", "skill": "chat", "title": "Remember", "state": "done", "says": "39 of 40 answers right. Nothing to fix." },
            { "kind": "lessons", "title": "Queue of lessons", "state": "done", "says": "2 lessons in the queue. 9 questions it never got right, for a stronger teacher." },
            { "kind": "weights", "title": "Weight-space training", "state": "held", "says": "Done outside the app: the Models project makes a repaired model file, and the original stays. When you switch to it, the finished weak points are measured again." }
        ],
        "job": if running { json!({ "id": "j", "when": "Sun, Dec 27, 2 AM to 8 AM", "state": "running", "says": "" }) } else { Value::Null },
        "run": if running { json!({ "state": "running", "says": "Search, edit 2 of 3. 18 of 60.", "perHour": 212 }) } else { Value::Null },
        "lora": { "says": "Checkpoint 2 is in use: the trained add-on that was found clearly better.", "back": true, "again": false },
        "history": [
            { "kind": "live", "title": "Chat: Sums", "when": "Sat, Dec 26", "change": "Added: - Check the units, then answer.", "why": "Sums was a weak point. Practice: 11 of 40 answers right before, 24 after.", "better": "Sums, hidden test: Fixed 14, broke 2 of 50 questions.", "leaned": "Nothing leaned the wrong way.", "replaced": "Version 1 of the skill", "undo": { "to": "skill", "body": { "skill": "chat", "version": 1, "only": true } } },
            { "kind": "back", "title": "Trained add-on: checkpoint 1", "when": "Sun, Dec 27", "change": "Checkpoint 1 is in use again.", "why": "The repair loop went back to it.", "undo": null },
            { "kind": "live", "title": "Trained add-on: checkpoint 2", "when": "Mon, Dec 28", "change": "A new trained add-on is loaded with the model.", "why": "It passed the rules for a clear win on questions it had never seen.", "replaced": "Checkpoint 1", "undo": { "to": "lora", "body": { "back": true } } }
        ],
        "estimate": "At 212 answers an hour, measured on this PC: an edit that goes nowhere takes up to 47 minutes, one that helps about 3.6 hours.",
        "beside": "Asked again with nothing changed, 21 of 200 questions broke and 24 came right.",
        "tries": [
            { "point": "Rates", "edit": "Added: - Write the units first.", "tier": "needs a fix", "word": "Needs weight programming", "says": "Passed practice. Hidden test: it won, but it hurt: Order. It needs weight programming (read from the signs: stuck replies: 5 of 9 broken answers).", "hidden": [] },
            { "point": "Sums", "edit": "Added: - Check the units, then answer.", "tier": "active", "word": "Active", "says": "Passed practice. Hidden test: active.", "hidden": ["Sums: Fixed 14, broke 2 of 50 questions. Change +21 points (95% range +9 to +33). Luck alone gives one this big less than 1 in 100 times."] },
            { "point": "Order", "edit": "Added: - List the names first.", "tier": "promising", "word": "Promising", "says": "Passed practice. Hidden test: promising.", "hidden": [] },
            { "point": "Order", "edit": "Removed: - Answer.", "tier": "dropped", "word": "Dropped", "says": "The quick try gained too little.", "hidden": [] }
        ],
        "lessons": [
            { "id": "l-order-01", "point": "Order", "question": "Ana finished ahead of Finn. Edie finished ahead of Ana. Who came first?", "answer": "Edie is ahead of Ana, and Ana of Finn.\nAnswer: Edie", "tools": [], "right": "2 of 4" },
            { "id": "l-order-07", "point": "Order", "question": "Leo was not last. Jon finished ahead of Leo. Who came last?", "answer": "Answer: Mia", "tools": ["calculate"], "right": "1 of 4" }
        ],
        "changed": [{ "skill": "chat", "now": 2, "versions": [{ "why": "Built in" }, { "why": "Self-improvement: Sums", "from": "x", "when": "Sat, Dec 26" }, { "why": "Self-improvement: Order", "from": "y", "when": "Sun, Dec 27" }] }]
    })
}
