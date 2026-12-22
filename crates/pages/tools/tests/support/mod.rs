//! A fake brain for the Tools and Routines page tests: a small HTTP server on 127.0.0.1 that answers each route with
//! canned JSON and records every request, plus a harness that draws a page headless and delivers its replies.
//! Never the real computer.
#![allow(dead_code)]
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
    /// "GET /api/x?id=1" or "GET /api/x" -> answer. The full path with its query wins; no answer gives `{}`.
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
                        if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); }
                    }
                    let mut buf = vec![0u8; len];
                    let _ = r.read_exact(&mut buf);
                    let body = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                    let bare = path.split('?').next().unwrap_or("").to_string();
                    log.lock().unwrap().push(Req { method: method.clone(), path: path.clone(), body });
                    let m = routes.lock().unwrap();
                    let (code, ans) = m.get(&format!("{method} {path}")).or_else(|| m.get(&format!("{method} {bare}"))).cloned().unwrap_or((200, json!({})));
                    drop(m);
                    let text = ans.to_string();
                    let _ = write!(s, "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}", text.len());
                });
            }
        });
        me
    }
    pub fn on(&self, method: &str, path: &str, v: Value) -> &Self { self.routes.lock().unwrap().insert(format!("{method} {path}"), (200, v)); self }
    pub fn fail(&self, method: &str, path: &str, code: u16, error: &str) -> &Self { self.routes.lock().unwrap().insert(format!("{method} {path}"), (code, json!({ "error": error }))); self }
    pub fn log(&self) -> Vec<Req> { self.log.lock().unwrap().clone() }
    pub fn calls(&self, method: &str, path: &str) -> Vec<Req> { self.log().into_iter().filter(|r| r.method == method && r.path.split('?').next() == Some(path)).collect() }
    pub fn last_body(&self, method: &str, path: &str) -> Value { self.calls(method, path).last().unwrap_or_else(|| panic!("no {method} {path}")).body.clone() }
    pub fn clear(&self) { self.log.lock().unwrap().clear(); }
}

/// A recorded answer of the real brain from `crates/brain/tests/golden/<file>.json`, by its "METHOD path [body]" key.
pub fn golden(file: &str, key: &str) -> Value {
    let raw = std::fs::read_to_string(format!("{}/../../brain/tests/golden/{file}.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let all: Value = serde_json::from_str(&raw).unwrap();
    all[key]["body"].clone()
}

/// A page that can say how many calls it has in flight.
pub trait Busy { fn busy(&self) -> usize; }
impl Busy for lightsmith_page_tools::ToolsPage { fn busy(&self) -> usize { self.in_flight() } }
impl Busy for lightsmith_page_tools::RoutinesPage { fn busy(&self) -> usize { self.in_flight() } }

pub struct Harness<P: Page + Busy> {
    pub ctx: egui::Context,
    pub cx: Ctx,
    pub rx: Receiver<Reply>,
    pub page: P,
    pub brain: FakeBrain,
    pub input: Vec<egui::Event>,
}

impl<P: Page + Busy> Harness<P> {
    pub fn new(page: P, brain: FakeBrain) -> Self {
        let ctx = egui::Context::default();
        lightsmith_ui::install(&ctx, lightsmith_ui::tokens::Theme::dark());
        let (mut cx, rx) = Ctx::new(Brain::new(brain.port), || {});
        let mut page = page;
        page.start(&mut cx);
        Harness { ctx, cx, rx, page, brain, input: Vec::new() }
    }

    /// Draws one frame, with any queued input events.
    pub fn frame(&mut self) {
        let (page, cx) = (&mut self.page, &mut self.cx);
        let events = std::mem::take(&mut self.input);
        let _ = self.ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), events, ..Default::default() }, |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx));
        });
    }

    /// Delivers replies until no call is in flight (or 5 s pass), drawing a frame after each.
    pub fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            while let Ok(r) = self.rx.try_recv() { self.page.on_reply(r, &mut self.cx); self.frame(); }
            if self.page.busy() == 0 {
                std::thread::sleep(Duration::from_millis(20));
                while let Ok(r) = self.rx.try_recv() { self.page.on_reply(r, &mut self.cx); }
                if self.page.busy() == 0 { break; }
            }
            if Instant::now() > end { panic!("calls still in flight after 5 s"); }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.frame();
    }

    /// Runs `f` on the page with the context, then waits for its calls.
    pub fn with(&mut self, f: impl FnOnce(&mut P, &mut Ctx)) {
        f(&mut self.page, &mut self.cx);
        self.settle();
    }
}
