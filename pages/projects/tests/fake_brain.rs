// The Projects page against a fake brain: a small HTTP server on a free port of 127.0.0.1 that answers the calls the
// page makes (/api/topics, /api/topics/messages, /api/chats, /api/search, /api/topics/forget-preview and the POSTs)
// with fixed answers, and records every POST. The page runs as it does in the window: answers are pumped into it and
// every frame is drawn (headless), so the drawing code runs too. Nothing real is touched; the server thread ends with
// the test process.
//
// LIGHTSMITH_SHOT_DIR=dir also writes pictures of the page (projects-*.png) drawn on the CPU.
use lightsmith_page_projects::{model, ProjectsPage, Tab};
use lightsmith_shell::{Brain, Ctx, Page, Reply};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 }

type Posts = Arc<Mutex<Vec<(String, Value)>>>;

fn answer(path: &str, now: u64) -> Value {
    let day = 86_400_000;
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    match route {
        "/api/topics" => json!([
            { "id": "t1", "name": "Release checklist", "project": "Lightsmith", "summary": "Steps before a release goes out", "pinned": true, "lastSeen": now - 2 * day, "messages": 3,
              "note": "Build on all three systems, then sign. The owner presses publish.", "open": ["Who signs the Mac build?"], "fade": null },
            { "id": "t2", "name": "Engine start flags", "project": "Lightsmith", "summary": "Which flags the engine launcher passes", "lastSeen": now - 5 * day, "messages": 2,
              "note": "", "suggested": { "note": "Context size comes from the model card." } },
            { "id": "t3", "name": "Vegetable garden", "project": "", "summary": "", "note": "Tomatoes after the last frost.", "lastSeen": now - 30 * day, "messages": 1,
              "fade": { "n": 3, "unit": "months" } },
        ]),
        "/api/topics/messages" => {
            assert!(query.starts_with("id="), "{}", query);
            json!([
                { "session": "chat-1", "chat": "Release day", "msgId": "m1", "role": "user", "at": now - 2 * day, "text": "What do we check before a release?" },
                { "session": "chat-1", "chat": "Release day", "msgId": "m2", "role": "assistant", "at": now - 2 * day + 60_000, "text": "Build and test on Windows, Mac and Linux, then sign the builds." },
            ])
        }
        "/api/chats" => json!({ "chats": [
            { "id": "chat-1", "title": "Release day", "messages": 14, "lastTouched": now - 2 * day, "summary": "Planned the release steps and who signs each build.", "pinned": true },
            { "id": "chat-2", "title": "Engine flags", "messages": 6, "lastTouched": now - 5 * day, "summary": "", "pinned": false },
            { "id": "chat-3", "title": "Notes from a ChatGPT export", "messages": 40, "lastTouched": now - 40 * day, "summary": "", "pinned": false, "from": "chatgpt" },
          ], "tidied": [{ "title": "Printer setup", "summary": "Set the printer to duplex by default.", "from": now - 90 * day, "to": now - 80 * day }] }),
        "/api/search" => {
            assert!(query.starts_with("q=release"), "{}", query);
            json!([
                { "type": "topic", "id": "t1", "title": "Lightsmith > Release checklist", "snippet": "Steps before a release goes out", "at": now - 2 * day },
                { "type": "summary", "session": "chat-1", "title": "Summary: Release day", "snippet": "Planned the release steps…", "at": 0 },
                { "type": "chat", "session": "chat-1", "msgId": "m1", "who": "you", "title": "Release day", "snippet": "What do we check before a release?", "at": now - 2 * day },
                { "type": "chat", "session": "chat-1", "msgId": "m2", "who": "Bob", "title": "Release day", "snippet": "…then sign the builds before the release.", "at": now - 2 * day },
            ])
        }
        "/api/topics/forget-preview" => json!({ "topic": { "id": "t3", "name": "Vegetable garden" }, "mode": if query.contains("mode=all") { "all" } else { "note" },
            "chats": [{ "session": "chat-9", "count": 1, "sample": ["Tomatoes after the last frost?"] }], "messages": 1, "pictures": [], "memory": ["Grows tomatoes"], "keepsNote": true }),
        _ => json!({ "error": "not found" }),
    }
}

fn start() -> (u16, Posts) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let posts: Posts = Arc::default();
    let seen = posts.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            if r.read_line(&mut first).is_err() { continue; }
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
            let out = if method == "POST" {
                let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                seen.lock().unwrap().push((path.clone(), v));
                match path.as_str() {
                    "/api/topics/forget" => json!({ "messages": 1, "pictures": 0, "keptNote": true }),
                    "/api/hk/run" => json!({ "started": true }),
                    _ => json!({ "ok": true }),
                }
            } else { answer(&path, now_ms()) };
            reply(&mut s, &out);
        }
    });
    (port, posts)
}

fn reply(s: &mut TcpStream, body: &Value) {
    let b = body.to_string();
    let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", b.len(), b);
}

/// The page as the main window runs it, with no window.
struct Window { page: ProjectsPage, cx: Ctx, replies: Receiver<Reply>, egui: egui::Context }

impl Window {
    fn new(port: u16) -> Self {
        let (cx, replies) = Ctx::new(Brain::new(port), || {});
        let egui = egui::Context::default();
        lightsmith_ui::install(&egui, lightsmith_ui::tokens::Theme::dark());
        let mut w = Window { page: ProjectsPage::new(), cx, replies, egui };
        w.page.start(&mut w.cx);
        w
    }

    fn frame(&mut self) {
        while let Ok(r) = self.replies.try_recv() { if r.page == self.page.id() { self.page.on_reply(r, &mut self.cx); } }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1000.0, 720.0))), ..Default::default() };
        let (page, cx) = (&mut self.page, &mut self.cx);
        let _ = self.egui.run_ui(input, |ui| { egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx)); });
    }

    fn until(&mut self, what: &str, ok: impl Fn(&ProjectsPage) -> bool) {
        let t = Instant::now();
        while !ok(&self.page) {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {}", what);
            self.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        self.frame();
    }

    fn picture(&mut self, size: egui::Vec2, light: bool, path: &std::path::Path) {
        use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
        // A fresh egui context and renderer per picture: the frames drawn between pictures were never rendered, so
        // their font atlas updates would be missing from a kept renderer.
        let theme = if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() };
        let ctx = egui::Context::default();
        lightsmith_ui::install(&ctx, theme);
        let scale = 2.0;
        let (pw, ph) = ((size.x * scale) as usize, (size.y * scale) as usize);
        let mut buf = vec![[0u8; 4]; pw * ph];
        let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
        for _ in 0..5 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), size)), ..Default::default() };
            ctx.set_pixels_per_point(scale);
            let (page, cx) = (&mut self.page, &mut self.cx);
            let out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(theme.background).inner_margin(egui::Margin::same(24))).show_inside(ui, |ui| page.show(ui, cx));
            });
            let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
            r.render(&mut BufferMutRef::new(&mut buf, pw, ph), &prims, &out.textures_delta, out.pixels_per_point);
        }
        let mut pm = resvg::tiny_skia::Pixmap::new(pw as u32, ph as u32).unwrap();
        for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
        pm.save_png(path).unwrap();
    }
}

fn posted(p: &Posts, route: &str) -> Option<Value> { p.lock().unwrap().iter().rev().find(|(r, _)| r == route).map(|(_, v)| v.clone()) }

fn wait_post(p: &Posts, route: &str, w: &mut Window) -> Value {
    let t = Instant::now();
    loop {
        if let Some(v) = posted(p, route) { return v; }
        assert!(t.elapsed() < Duration::from_secs(10), "no POST to {}", route);
        w.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn topics_chats_search_pins_and_forget_work_against_the_brain_routes() {
    let (port, posts) = start();
    let mut w = Window::new(port);
    w.until("topics and chats", |p| p.topics_loaded && p.chats_loaded);
    assert_eq!(w.page.topics.len(), 3);
    assert_eq!(w.page.chats.len(), 3);
    assert_eq!(w.page.tidied.len(), 1);
    // The first topic opens by itself, with where it came up.
    assert_eq!(w.page.selected.as_deref(), Some("t1"));
    w.until("the topic's messages", |p| matches!(p.msgs.get("t1"), Some(Some(l)) if l.len() == 2));

    // Pins: a topic and a chat.
    w.page.pin_topic("t2", true, &w.cx);
    assert_eq!(wait_post(&posts, "/api/topics/pin", &mut w), json!({ "id": "t2", "pinned": true }));
    w.page.pin_chat("chat-2", true, &w.cx);
    assert_eq!(wait_post(&posts, "/api/pin", &mut w), json!({ "kind": "chats", "id": "chat-2", "pinned": true }));

    // The note: edited, saved, and the draft goes once the brain has it.
    w.page.drafts.insert("t1".into(), "Sign after the build passes.".into());
    w.page.save_note("t1", &w.cx);
    assert_eq!(wait_post(&posts, "/api/topics/edit", &mut w), json!({ "id": "t1", "note": "Sign after the build passes." }));
    w.until("the note to save", |p| p.note.as_ref().is_some_and(|n| n.0.starts_with("Note saved")));
    assert!(!w.page.drafts.contains_key("t1"));

    // Forget: a preview first, then the forget itself with the choice made.
    w.page.select("t3", &w.cx);
    w.page.ask_forget("t3", false, &w.cx);
    w.until("the forget preview", |p| p.forgetting.as_ref().is_some_and(|f| f.preview.is_some()));
    assert_eq!(w.page.forgetting.as_ref().unwrap().preview.as_ref().unwrap().messages, 1);
    w.page.forget(&w.cx);
    assert_eq!(wait_post(&posts, "/api/topics/forget", &mut w), json!({ "id": "t3", "mode": "note", "pictures": false }));
    w.until("the forget result", |p| p.note.as_ref().is_some_and(|n| n.0 == "Forgot 1 message; the note stays."));

    // Search waits for typing to pause, then lists results; a message result opens its chat in Chat.
    w.page.query = "release".into();
    w.page.typed();
    w.until("search results", |p| p.hits.len() == 4);
    assert_eq!(w.page.hits[3].who, "Assistant");
    let hit = w.page.hits[2].clone();
    w.page.open_hit(&hit, &mut w.cx);
    assert_eq!(w.cx.open_chat.as_deref(), Some("chat-1"));
    assert_eq!(w.cx.go_to, Some("chat"));
    // A topic result clears the search and shows the topic here.
    let hit = w.page.hits[0].clone();
    w.page.open_hit(&hit, &mut w.cx);
    assert!(!w.page.in_search());
    assert_eq!(w.page.selected.as_deref(), Some("t1"));

    // The Chats tab draws too.
    w.page.tab = Tab::Chats;
    w.frame();
    assert_eq!(model::chat_meta(&w.page.chats[2], now_ms()), "40 messages · Used 5 weeks ago · Imported from ChatGPT");
}

#[test]
fn a_brain_that_is_not_there_is_said_plainly() {
    // A port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut w = Window::new(port);
    w.until("the failure", |p| p.note.as_ref().is_some_and(|n| n.1));
    assert!(w.page.topics.is_empty());
}

#[test]
fn pictures_of_the_page() {
    let Ok(dir) = std::env::var("LIGHTSMITH_SHOT_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (port, _posts) = start();
    let mut w = Window::new(port);
    w.until("topics", |p| p.topics_loaded && p.chats_loaded && matches!(p.msgs.get("t1"), Some(Some(_))));
    let size = egui::vec2(1000.0, 720.0);
    w.picture(size, false, &dir.join("projects-topics-dark.png"));
    w.picture(size, true, &dir.join("projects-topics-light.png"));
    w.page.select("t2", &w.cx);
    w.until("t2", |p| matches!(p.msgs.get("t2"), Some(Some(_))));
    w.page.renaming = Some(lightsmith_page_projects::Rename { id: "t2".into(), name: "Engine start flags".into(), project: "Lightsmith".into() });
    w.picture(size, false, &dir.join("projects-topic-suggested.png"));
    w.page.select("t3", &w.cx);
    w.page.ask_forget("t3", false, &w.cx);
    w.until("preview", |p| p.forgetting.as_ref().is_some_and(|f| f.preview.is_some()));
    w.picture(size, false, &dir.join("projects-forget.png"));
    w.page.tab = Tab::Chats;
    w.picture(size, false, &dir.join("projects-chats.png"));
    w.page.query = "release".into();
    w.page.typed();
    w.until("hits", |p| p.hits.len() == 4);
    w.picture(size, false, &dir.join("projects-search.png"));
}
