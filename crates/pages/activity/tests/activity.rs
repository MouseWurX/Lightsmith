// The Activity page: the rules for each task and download (which buttons, what they send, what they say), then the
// page itself against a fake brain on a free port of 127.0.0.1, with every frame drawn headless. Nothing real is
// touched, and the clock is fixed.
//
// LIGHTSMITH_SHOT_DIR=dir also writes pictures of the page (activity-dark.png, activity-light.png).
use lightsmith_page_activity::model::*;
use lightsmith_page_activity::ActivityPage;
use lightsmith_shell::{Brain, Ctx, Page, Reply};
use lightsmith_ui::widgets::Status;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NOW: u64 = 1_765_000_000_000;
const MIN: u64 = 60_000;

fn queue() -> Value {
    json!([
        { "id": "a", "kind": "code", "text": "Fix the failing build", "state": "working", "status": "in progress", "at": NOW - 9 * MIN, "startedAt": NOW - 5 * MIN },
        { "id": "b", "kind": "research", "text": "Compare three NAS boxes", "state": "waiting", "status": "queued", "at": NOW - 3 * MIN },
        { "id": "c", "kind": "picture", "text": "Draw a lighthouse", "state": "waiting", "status": "queued", "at": NOW - 2 * MIN, "pics": 2 },
        { "id": "d", "kind": "chat", "text": "Summarise the report", "state": "waiting", "status": "queued", "at": NOW - MIN, "waitsFor": "Qwen3.6 35B-A3B" },
        { "id": "e", "kind": "data", "text": "Monthly bills sheet", "state": "paused", "status": "paused", "at": NOW - 60 * MIN, "pausedAt": NOW - 30 * MIN, "pausedFrom": "working" },
        { "id": "f", "kind": "chat", "text": "Write the release note", "state": "done", "status": "completed", "at": NOW - 300 * MIN, "doneAt": NOW - 120 * MIN },
        { "id": "g", "kind": "code", "text": "Port the parser", "state": "failed", "status": "failed", "at": NOW - 400 * MIN, "doneAt": NOW - 390 * MIN, "error": "The model server stopped answering." },
        { "id": "h", "kind": "chat", "text": "Tidy the notes", "state": "interrupted", "status": "interrupted", "at": NOW - 500 * MIN },
        { "id": "i", "kind": "housekeeping", "text": "Housekeeping round", "state": "cancelled", "status": "cancelled", "housekeeping": true, "at": NOW - 600 * MIN }
    ])
}

fn downloads() -> Value {
    json!([
        { "id": "m1", "name": "Qwen3.6 35B-A3B Q4_K_M", "kind": "model", "state": "downloading", "done": 5.0e9, "total": 2.0e10, "rate": 5.0e7, "eta": 300 },
        { "id": "m2", "name": "Whisper small", "kind": "model", "state": "queued" },
        { "id": "m3", "name": "Lamplight b6000", "kind": "engine", "state": "paused", "done": 1.0e7, "total": 4.0e7 },
        { "id": "m4", "name": "Gemma 4 12B", "kind": "model", "state": "failed", "error": "The connection dropped." },
        { "id": "m5", "name": "Piper voice", "kind": "model", "state": "done", "total": 6.0e7, "done": 6.0e7, "doneAt": NOW - 10 * MIN }
    ])
}

fn tasks() -> Vec<Task> { read_tasks(&queue()) }
fn task(id: &str) -> Task { tasks().into_iter().find(|t| t.id == id).unwrap() }

#[test]
fn each_task_gets_the_buttons_its_state_allows() {
    use TaskAct::*;
    assert_eq!(task("a").actions(), vec![Pause, Stop, Remove]);
    assert_eq!(task("b").actions(), vec![Up, Down, Pause, Remove]);
    assert_eq!(task("d").actions(), vec![Up, Down, Remove], "a task waiting for a download can't be paused");
    assert_eq!(task("e").actions(), vec![Resume, Remove]);
    assert_eq!(task("f").actions(), vec![Remove]);
    assert_eq!(task("g").actions(), vec![Retry, Remove]);
    assert_eq!(task("h").actions(), vec![Retry, Remove]);
    assert_eq!(task("h").actions()[0].label(&task("h")), "Continue");
    assert_eq!(task("g").actions()[0].label(&task("g")), "Try again");
    assert_eq!(task("i").actions(), vec![Remove], "a housekeeping round only comes off the list");
    let waiting = Task::from(&json!({ "id": "n", "state": "working", "status": "needs you" }));
    assert_eq!(waiting.actions(), vec![OpenChat, Pause, Stop, Remove]);
}

#[test]
fn each_task_says_where_it_stands_in_plain_words() {
    assert_eq!(task("a").detail(NOW), "Started 5 min ago.");
    assert_eq!(task("b").detail(NOW), "Added 3 min ago.");
    assert_eq!(task("d").detail(NOW), "Starts by itself when Qwen3.6 35B-A3B finishes downloading.");
    assert_eq!(task("d").badge(), (Status::Off, "Waiting for a download".into()));
    assert_eq!(task("e").detail(NOW), "Paused 30 min ago. Resume continues from where it stopped.");
    assert_eq!(task("f").detail(NOW), "Completed 2 h ago.");
    assert_eq!(task("g").detail(NOW), "The model server stopped answering.");
    assert_eq!(task("g").badge(), (Status::Bad, "Failed".into()));
    assert_eq!(task("h").detail(NOW), "Interrupted 8 h ago.");
    assert_eq!(task("i").badge(), (Status::Off, "Stopped".into()));
    let sent = Task::from(&json!({ "id": "s", "state": "working", "status": "delegated", "delegatedTo": { "copy": "Laptop", "label": "another computer", "sent": true } }));
    assert_eq!(sent.badge(), (Status::Busy, "Sent to Laptop".into()));
    assert_eq!(sent.detail(NOW), "Laptop (another computer) is working on it.");
    let game = Task::from(&json!({ "id": "q", "state": "waiting", "status": "queued", "gaming": { "tag": "Waits for the game", "hint": "Starts when the game closes." } }));
    assert_eq!(game.badge(), (Status::Off, "Waits for the game".into()));
    assert_eq!(game.detail(NOW), "Starts when the game closes.");
    for t in tasks() { assert!(!t.detail(NOW).contains("Bob"), "{}", t.detail(NOW)); }
}

#[test]
fn filters_split_the_list_and_finished_ones_show_newest_first() {
    let all = tasks();
    assert_eq!(count(&all, Filter::Open), 5);
    assert_eq!(count(&all, Filter::Completed), 1);
    assert_eq!(count(&all, Filter::Problems), 3);
    let ids = |f| shown(&all, f).iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(Filter::Open), ["a", "b", "c", "d", "e"]);
    assert_eq!(ids(Filter::Problems), ["i", "h", "g"]);
    assert!(can_clear(&all));
    assert!(!can_clear(&all[..5]));
    assert!(Filter::Open.empty(0).starts_with("No tasks yet."));
    assert!(Filter::Open.empty(3).starts_with("No open tasks."));
}

#[test]
fn moving_a_waiting_task_names_the_one_it_goes_in_front_of() {
    let all = tasks();
    // Waiting, in order: b, c, d.
    assert_eq!(task_call(&all, "c", TaskAct::Up).unwrap().body, json!({ "id": "c", "before": "b" }));
    assert_eq!(task_call(&all, "b", TaskAct::Down).unwrap().body, json!({ "id": "b", "before": "d" }));
    assert_eq!(task_call(&all, "c", TaskAct::Down).unwrap().body, json!({ "id": "c", "before": null }), "to the end of the line");
    assert!(task_call(&all, "b", TaskAct::Up).is_none(), "already first");
    assert!(task_call(&all, "d", TaskAct::Down).is_none(), "already last");
    assert_eq!(task_call(&all, "a", TaskAct::Stop).unwrap(), Call { route: "/api/queue/cancel", body: json!({ "id": "a" }) });
    assert_eq!(task_call(&all, "h", TaskAct::Retry).unwrap().route, "/api/queue/retry");
    assert!(task_call(&all, "a", TaskAct::OpenChat).is_none());
}

#[test]
fn downloads_show_progress_and_the_right_buttons() {
    use DlAct::*;
    let list = read_downloads(&downloads());
    let d = |id: &str| list.iter().find(|x| x.id == id).unwrap().clone();
    assert_eq!(d("m1").detail(NOW), "4.7 GB of 18.6 GB (25%) · 48 MB/s · about 5 min left");
    assert_eq!(d("m1").share(), Some(0.25));
    assert_eq!(d("m1").actions(NOW), vec![Up, Down, Pause, Cancel]);
    assert_eq!(d("m2").actions(NOW), vec![Up, Down, Pause, Cancel]);
    assert_eq!(d("m3").actions(NOW), vec![Up, Down, Resume, Cancel]);
    assert_eq!(Pause.tip(&d("m3")), "An engine download starts over when resumed.");
    assert_eq!(d("m4").actions(NOW), vec![Up, Down, Resume, Cancel, Remove]);
    assert_eq!(Resume.label(&d("m4")), "Try again");
    assert_eq!(d("m4").detail(NOW), "The connection dropped.");
    assert_eq!(d("m5").actions(NOW), vec![Remove]);
    assert_eq!(d("m5").detail(NOW), "57 MB · finished 10 min ago");
    let retry = Download::from(&json!({ "id": "r", "state": "queued", "retryAt": NOW + 12_000 }));
    assert_eq!(retry.badge(NOW), (Status::Warn, "Retrying"));
    assert_eq!(retry.actions(NOW), vec![Up, Down, Cancel], "no Pause while it waits to try again");
    assert_eq!(retry.detail(NOW), "trying again in 12 s");
    assert_eq!(download_call(&list, "m2", Up).unwrap().body, json!({ "id": "m2", "before": "m1" }));
    assert_eq!(download_call(&list, "m1", Cancel).unwrap().route, "/api/models/cancel");
    let mut m = d("m1");
    m.tick(&json!({ "type": "download", "id": "m1", "done": 1.0e10, "rate": 6.0e7, "eta": 150 }));
    assert_eq!(m.share(), Some(0.5));
    assert_eq!(m.total, 2.0e10, "a tick without a size keeps the known one");
}

#[test]
fn the_model_state_reads_as_a_badge() {
    assert_eq!(now_from(&json!({ "type": "status", "state": "thinking", "model": "Qwen3.6" })), Some((Status::Busy, "Working · Qwen3.6".into())));
    assert_eq!(now_from(&json!({ "type": "status", "state": "idle" })), Some((Status::Ok, "Ready".into())));
    assert_eq!(now_from(&json!({ "type": "status" })), None);
}

#[test]
fn times_and_sizes_in_words() {
    assert_eq!(ago(Some(NOW - 5_000), NOW), "just now");
    assert_eq!(ago(Some(NOW - 26 * 3_600_000), NOW), "yesterday");
    assert_eq!(ago(Some(NOW - 3 * 86_400_000), NOW), "3 days ago");
    assert_eq!(ago(None, NOW), "");
    assert_eq!(size(512.0), "512 bytes");
    assert_eq!(clock(45.0), "45 s");
    assert_eq!(clock(3_900.0), "1 h 5 min");
}

// ---------- The page against a fake brain ----------

struct Fake { port: u16, posts: Arc<Mutex<Vec<(String, Value)>>> }

fn fake() -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let posts = Arc::new(Mutex::new(Vec::new()));
    let seen = posts.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let seen = seen.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                if r.read_line(&mut first).is_err() { return; }
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).is_err() || h.trim().is_empty() { break; }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); }
                }
                let mut body = vec![0u8; len];
                let _ = r.read_exact(&mut body);
                let mut parts = first.split_whitespace();
                let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or("").to_string());
                if path == "/api/events" {
                    // The stream: one status event, then held open until the test ends.
                    let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\ndata: {}\n\n", json!({ "type": "status", "state": "thinking", "model": "Qwen3.6 35B-A3B" }));
                    let _ = s.flush();
                    std::thread::sleep(Duration::from_secs(30));
                    return;
                }
                let answer = match (method, path.as_str()) {
                    ("GET", "/api/queue") => queue(),
                    ("GET", "/api/downloads") => downloads(),
                    ("POST", p) => { seen.lock().unwrap().push((p.to_string(), serde_json::from_slice(&body).unwrap_or(Value::Null))); json!({ "ok": true }) }
                    _ => json!({ "error": "not found" }),
                };
                let b = answer.to_string();
                let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", b.len(), b);
            });
        }
    });
    Fake { port, posts }
}

struct Window { page: ActivityPage, cx: Ctx, replies: Receiver<Reply>, events: Receiver<Value>, egui: egui::Context }

impl Window {
    fn new(port: u16) -> Self {
        let brain = Brain::new(port);
        let (cx, replies) = Ctx::new(brain.clone(), || {});
        let (tx, events) = channel();
        brain.listen(tx, || {});
        let egui = egui::Context::default();
        lightsmith_ui::install(&egui, lightsmith_ui::tokens::Theme::dark());
        let mut w = Window { page: ActivityPage::with_clock(Box::new(|| NOW)), cx, replies, events, egui };
        w.page.start(&mut w.cx);
        w
    }
    fn frame(&mut self) {
        while let Ok(ev) = self.events.try_recv() { self.page.on_event(&ev, &mut self.cx); }
        while let Ok(r) = self.replies.try_recv() { if r.page == self.page.id() { self.page.on_reply(r, &mut self.cx); } }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1000.0, 760.0))), ..Default::default() };
        let (page, cx) = (&mut self.page, &mut self.cx);
        let _ = self.egui.run_ui(input, |ui| { egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx)); });
    }
    fn until(&mut self, what: &str, ok: impl Fn(&ActivityPage) -> bool) {
        let t = Instant::now();
        while !ok(&self.page) {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {}", what);
            self.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        self.frame();
    }
    fn picture(&mut self, size: egui::Vec2, path: &std::path::Path) {
        use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
        let scale = 2.0;
        let (pw, ph) = ((size.x * scale) as usize, (size.y * scale) as usize);
        let mut buf = vec![[0u8; 4]; pw * ph];
        let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
        let t = lightsmith_ui::theme_of(&self.egui);
        for _ in 0..5 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), size)), ..Default::default() };
            self.egui.set_pixels_per_point(scale);
            let (page, cx) = (&mut self.page, &mut self.cx);
            let out = self.egui.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(t.background).inner_margin(egui::Margin::same(24))).show_inside(ui, |ui| page.show(ui, cx));
            });
            let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
            r.render(&mut BufferMutRef::new(&mut buf, pw, ph), &prims, &out.textures_delta, out.pixels_per_point);
        }
        let mut pm = resvg::tiny_skia::Pixmap::new(pw as u32, ph as u32).unwrap();
        for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
        pm.save_png(path).unwrap();
    }
}

#[test]
fn the_page_reads_both_lists_follows_the_model_and_sends_each_button() {
    let f = fake();
    let mut w = Window::new(f.port);
    w.until("the lists", |p| p.tasks.len() == 9 && p.downloads.len() == 5);
    w.until("the model's state", |p| p.now.is_some());
    assert_eq!(w.page.now, Some((Status::Busy, "Working · Qwen3.6 35B-A3B".into())));
    assert_eq!(w.page.needs_you(), 0);

    w.page.task_act("c", TaskAct::Up, &mut w.cx);
    w.page.task_act("a", TaskAct::Stop, &mut w.cx);
    w.page.download_act("m3", DlAct::Resume, &mut w.cx);
    w.page.clear_tasks(&mut w.cx);
    w.until("four posts", |_| f.posts.lock().unwrap().len() == 4);
    let mut posts = f.posts.lock().unwrap().clone();
    posts.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(posts, vec![
        ("/api/models/resume".to_string(), json!({ "id": "m3" })),
        ("/api/queue/cancel".to_string(), json!({ "id": "a" })),
        ("/api/queue/clear".to_string(), json!({})),
        ("/api/queue/move".to_string(), json!({ "id": "c", "before": "b" })),
    ]);
    // Open Chat goes to the chat page and calls nothing.
    w.page.task_act("x", TaskAct::OpenChat, &mut w.cx);
    assert_eq!(w.cx.go_to, Some("chat"));

    // Events replace the lists, and a progress tick moves the bar.
    w.page.on_event(&json!({ "type": "download", "id": "m1", "done": 1.0e10 }), &mut w.cx);
    assert_eq!(w.page.downloads[0].share(), Some(0.5));
    w.page.on_event(&json!({ "type": "queue", "jobs": [{ "id": "z", "text": "One left", "state": "working", "status": "needs you" }] }), &mut w.cx);
    assert_eq!(w.page.tasks.len(), 1);
    assert_eq!(w.page.needs_you(), 1);
    w.frame();

    if let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        w.page.on_event(&json!({ "type": "queue", "jobs": queue() }), &mut w.cx);
        w.page.on_event(&json!({ "type": "downloads", "items": downloads() }), &mut w.cx);
        w.picture(egui::vec2(1000.0, 900.0), &dir.join("activity-dark.png"));
        lightsmith_ui::install(&w.egui, lightsmith_ui::tokens::Theme::light());
        w.picture(egui::vec2(1000.0, 900.0), &dir.join("activity-light.png"));
    }
}

#[test]
fn every_filter_draws_with_no_brain_at_all() {
    // A port nothing listens on: the page still draws, says it is reading, and never panics.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let mut w = Window::new(port);
    for f in Filter::ALL { w.page.filter = f; w.frame(); }
    assert!(!w.page.loaded);
    w.page.on_event(&json!({ "type": "queue", "jobs": [] }), &mut w.cx);
    for f in Filter::ALL { w.page.filter = f; w.frame(); }
}
