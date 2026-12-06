// Data tools against a fake brain on a free port of 127.0.0.1, answering the routes Bob's brain answers for the
// passcode lock, people and Tidy up. The page runs as the window runs it (replies pumped in, frames drawn headless).
// Nothing real is touched: the fake keeps everything in memory, and its thread ends with the test.
use lightsmith_page_data::{DataPage, Tab};
use lightsmith_shell::{Brain, Ctx, Page, Reply};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Brainy { locked: bool, cookies: Vec<String>, posts: Vec<(String, Value)>, tidied: bool }

const LOCK_PAGE: &str = r#"<form method="post" action="/unlock"><select id="w" name="who"><option value="main">The owner</option><option value="p1">Ana</option></select><input name="code"></form>"#;

fn send(s: &mut TcpStream, code: u16, extra: &str, ctype: &str, body: &str) {
    let _ = write!(s, "HTTP/1.1 {} X\r\ncontent-type: {}\r\ncontent-length: {}\r\n{}connection: close\r\n\r\n{}", code, ctype, body.len(), extra, body);
}

fn serve(mut s: TcpStream, b: Arc<Mutex<Brainy>>) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut line = String::new();
    if r.read_line(&mut line).is_err() { return; }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let (mut len, mut cookie) = (0usize, String::new());
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).is_err() || h.trim().is_empty() { break; }
        let l = h.to_ascii_lowercase();
        if let Some(v) = l.strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); }
        if l.starts_with("cookie:") { cookie = h[7..].trim().to_string(); }
    }
    let mut body = vec![0u8; len];
    let _ = r.read_exact(&mut body);
    let text = String::from_utf8_lossy(&body).to_string();
    let mut g = b.lock().unwrap();
    g.cookies.push(cookie.clone());
    let let_in = !g.locked || cookie == "bob_lock=t0k3n";
    let j = |s: &mut TcpStream, v: Value| send(s, 200, "", "application/json", &v.to_string());
    match (method.as_str(), path.as_str()) {
        ("GET", "/api/lock/state") => j(&mut s, json!({ "enabled": true, "locked": !let_in })),
        ("GET", "/") if !let_in => send(&mut s, 401, "", "text/html", LOCK_PAGE),
        ("POST", "/unlock") => {
            if text.contains("code=1234") { g.locked = false; send(&mut s, 303, "location: /\r\nset-cookie: bob_lock=t0k3n; HttpOnly; Path=/\r\n", "text/plain", ""); }
            else { send(&mut s, 401, "", "text/html", r#"<p class="bad" role="alert">That passcode isn&#39;t right.</p>"#); }
        }
        (_, p) if p.starts_with("/api/") && !let_in => send(&mut s, 401, "", "application/json", r#"{"error":"Bob is locked.","locked":true}"#),
        ("GET", "/api/hk") => j(&mut s, json!({ "settings": { "enabled": false }, "items": if g.tidied { json!([]) } else { json!([
            { "key": "c:1", "kind": "chats", "label": "Trip plans", "bytes": 2048, "def": "summarize", "actions": ["summarize", "delete"], "ref": "chat-1" },
            { "key": "l:1", "kind": "logs", "label": "old.log", "bytes": 10, "def": "delete", "actions": ["delete"] } ]) } })),
        ("POST", "/api/hk/tidy") => {
            g.posts.push(("/api/hk/tidy".into(), serde_json::from_str(&text).unwrap_or(Value::Null)));
            g.tidied = true;
            j(&mut s, json!({ "results": [{ "key": "c:1", "done": "kept" }, { "key": "l:1", "done": "deleted" }], "items": [] }))
        }
        ("GET", "/api/everyday/profiles") => j(&mut s, json!({ "on": true, "current": "main", "ownerName": "Sam", "list": [{ "id": "p1", "name": "Ana", "passcode": false }] })),
        ("GET", "/api/lock") => j(&mut s, json!({ "enabled": true, "passcodeSet": true, "idleMinutes": 0, "minLength": 4 })),
        ("POST", "/api/lock/now") => { g.locked = true; j(&mut s, json!({ "ok": true })) }
        _ => send(&mut s, 404, "", "application/json", "{}"),
    }
}

fn fake(locked: bool) -> (u16, Arc<Mutex<Brainy>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let b = Arc::new(Mutex::new(Brainy { locked, ..Default::default() }));
    let b2 = b.clone();
    std::thread::spawn(move || for s in l.incoming().flatten() { let b = b2.clone(); std::thread::spawn(move || serve(s, b)); });
    (port, b)
}

struct Win { page: DataPage, cx: Ctx, rx: Receiver<Reply>, egui: egui::Context }

impl Win {
    fn new(port: u16) -> Win {
        let (cx, rx) = Ctx::new(Brain::new(port), || {});
        let egui = egui::Context::default();
        lightsmith_ui::install(&egui, lightsmith_ui::tokens::Theme::dark());
        let mut w = Win { page: DataPage::new(), cx, rx, egui };
        w.page.start(&mut w.cx);
        w
    }
    fn frame(&mut self) {
        while let Ok(r) = self.rx.try_recv() { self.page.on_reply(r, &mut self.cx); }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1000.0, 760.0))), ..Default::default() };
        let (page, cx) = (&mut self.page, &mut self.cx);
        let _ = self.egui.run_ui(input, |ui| { egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx)); });
    }
    /// LIGHTSMITH_SHOT_DIR=dir: a picture of the page, 2 pixels per point, as the window draws it (rail excluded).
    fn shot(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("LIGHTSMITH_SHOT_DIR") else { return };
        use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
        let (size, scale) = (egui::vec2(900.0, 640.0), 2.0);
        let (pw, ph) = ((size.x * scale) as usize, (size.y * scale) as usize);
        let mut buf = vec![[0u8; 4]; pw * ph];
        // A context and renderer of its own, so every texture (fonts, icons) reaches this renderer.
        let ctx = egui::Context::default();
        lightsmith_ui::install(&ctx, lightsmith_ui::tokens::Theme::dark());
        let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
        let t = lightsmith_ui::theme_of(&ctx);
        for _ in 0..4 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), size)), ..Default::default() };
            ctx.set_pixels_per_point(scale);
            let (page, cx) = (&mut self.page, &mut self.cx);
            let out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(t.background).inner_margin(egui::Margin::same(24))).show_inside(ui, |ui| page.show(ui, cx));
            });
            let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
            r.render(&mut BufferMutRef::new(&mut buf, pw, ph), &prims, &out.textures_delta, out.pixels_per_point);
        }
        let mut pm = resvg::tiny_skia::Pixmap::new(pw as u32, ph as u32).unwrap();
        for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
        pm.save_png(std::path::Path::new(&dir).join(name)).unwrap();
    }
    fn until(&mut self, what: &str, ok: impl Fn(&DataPage) -> bool) {
        let t = Instant::now();
        while !ok(&self.page) { assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {}", what); self.frame(); std::thread::sleep(Duration::from_millis(10)); }
        self.frame();
    }
}

// One test runs the lock from start to end: the brain's lock token is one per program.
#[test]
fn the_lock_screen_opens_with_the_passcode_and_every_call_then_carries_its_token() {
    let (port, brain) = fake(true);
    let mut w = Win::new(port);
    w.until("the lock screen", |p| p.screen.locked && p.screen.people.len() == 2);
    assert!(w.page.full_window(), "the lock screen takes the whole window");
    assert_eq!(w.page.screen.people[1], ("p1".to_string(), "Ana".to_string()));
    w.shot("data-lock-screen.png");

    w.page.screen.code = "0000".into();
    unlock(&mut w);
    w.until("the wrong passcode's reason", |p| p.screen.error.is_some());
    assert_eq!(w.page.screen.error.as_deref(), Some("That passcode isn't right."));
    assert!(w.page.screen.locked);

    w.page.screen.code = "1234".into();
    unlock(&mut w);
    w.until("the lock to open", |p| !p.screen.locked);
    assert!(w.cx.restart_pages, "every page starts again once the lock opens");
    let b = Brain::new(port);
    b.get("/api/lock").unwrap();
    assert_eq!(brain.lock().unwrap().cookies.last().map(|c| c.as_str()), Some("bob_lock=t0k3n"), "later calls carry the token");

    // Lock now: the lock screen comes back and the token is forgotten.
    w.page.tab = Tab::Passcode;
    w.page.start(&mut w.cx);
    w.until("the lock settings", |p| p.lock.view.is_some());
    w.shot("data-passcode.png");
    b.post("/api/lock/now", &json!({})).unwrap();
    w.page.on_reply(Reply { page: "data", tag: "lock-now".into(), result: Ok(json!({ "ok": true })) }, &mut w.cx);
    assert!(w.page.screen.locked);
    b.get("/api/lock/state").unwrap();
    assert_eq!(brain.lock().unwrap().cookies.last().map(|c| c.as_str()), Some(""), "the token is forgotten");
    lightsmith_shell::net::forget_lock_cookie();
}

fn unlock(w: &mut Win) {
    // The Unlock button, as the lock screen presses it.
    let (base, who, code) = (w.cx.brain.base.clone(), w.page.screen.who.clone(), std::mem::take(&mut w.page.screen.code));
    w.cx.spawn("data", "unlock", move |_| lightsmith_page_data::lock::unlock(&base, &who, &code).map(|()| Value::Null));
}

#[test]
fn tidy_up_asks_first_and_sends_every_choice() {
    let (port, brain) = fake(false);
    let mut w = Win::new(port);
    w.until("the items", |p| p.tidy.items.as_ref().is_some_and(|i| i.len() == 2));
    assert!(!w.page.screen.locked);
    w.page.tidy.picks.set("c:1", "keep");
    assert_eq!(w.page.tidy.picks.tally(w.page.tidy.items.as_ref().unwrap()), (1, 10));
    w.frame();
    assert!(brain.lock().unwrap().posts.is_empty(), "nothing is tidied until you confirm");
    w.shot("data-tidy.png");
    let body = w.page.tidy.picks.body(w.page.tidy.items.as_ref().unwrap());
    let b = Brain::new(port);
    let v = b.post("/api/hk/tidy", &body).unwrap();
    w.page.on_reply(Reply { page: "data", tag: "hk-tidy".into(), result: Ok(v) }, &mut w.cx);
    let sent = brain.lock().unwrap().posts[0].1.clone();
    assert_eq!(sent, json!({ "choices": [{ "key": "c:1", "action": "keep" }, { "key": "l:1", "action": "delete" }] }));
    assert!(w.page.tidy.note.as_ref().unwrap().1.starts_with("1 tidied, 1 kept."));
    w.page.tab = Tab::People;
    w.until("the people", |p| p.people.view.is_some());
    w.frame();
    w.shot("data-people.png");
    assert_eq!(w.page.people.view.as_ref().unwrap().current_name(), "Sam");
}
