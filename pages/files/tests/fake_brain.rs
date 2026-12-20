// The Files page against a fake brain: a small HTTP server on a free port of 127.0.0.1 that answers the routes the
// page uses (/api/made, /api/thumb, /api/file, /api/file/peek, /api/refs and its writes, /refs/*) the way Bob's brain
// does. The page runs as it does in the window: answers are pumped into it and every frame is drawn (headless), so the
// drawing code runs too. Files to open live in the test's own temporary folder; opening is recorded, never done.
//
// LIGHTSMITH_SHOT_DIR=dir also writes pictures of the page (files-made-dark.png, files-refs-dark.png and light ones).
use image::{ImageEncoder, Rgb, RgbImage};
use lightsmith_page_files::model::MadeKind;
use lightsmith_page_files::{FilesPage, Load, Shell, Tab};
use lightsmith_shell::{Brain, Ctx, Page, Reply};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 }

/// A picture to serve: a soft two-colour gradient.
fn png(w: u32, h: u32, a: [u8; 3], b: [u8; 3]) -> Vec<u8> {
    let img = RgbImage::from_fn(w, h, |x, y| {
        let k = (x as f32 / w as f32 * 0.6 + y as f32 / h as f32 * 0.4).min(1.0);
        Rgb([0, 1, 2].map(|i| (a[i] as f32 * (1.0 - k) + b[i] as f32 * k) as u8))
    });
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8).unwrap();
    out
}

#[derive(Default)]
struct Seen { posts: Vec<(String, Value)>, uploads: Vec<(String, String, usize)>, gets: Vec<String> }

struct Fake { port: u16, seen: Arc<Mutex<Seen>> }

fn reply(s: &mut TcpStream, code: u16, ct: &str, body: &[u8]) {
    let _ = write!(s, "HTTP/1.1 {} OK\r\ncontent-type: {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", code, ct, body.len());
    let _ = s.write_all(body);
}
fn json_reply(s: &mut TcpStream, code: u16, v: &Value) { reply(s, code, "application/json", v.to_string().as_bytes()) }

fn query(target: &str, key: &str) -> String {
    let q = target.split_once('?').map(|x| x.1).unwrap_or("");
    let raw = q.split('&').find_map(|kv| kv.strip_prefix(&format!("{}=", key))).unwrap_or("");
    let b = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() { out.push(u8::from_str_radix(&raw[i + 1..i + 3], 16).unwrap()); i += 3; } else { out.push(if b[i] == b'+' { b' ' } else { b[i] }); i += 1; }
    }
    String::from_utf8(out).unwrap()
}

fn start(dir: &Path) -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let p = |n: &str| dir.join(n).to_string_lossy().to_string();
    let now = now_ms();
    let made = json!([
        { "type": "file", "kind": "image", "name": "harbour-at-dusk.png", "path": p("harbour-at-dusk.png"), "bytes": 2_412_000, "canOpen": true, "at": now - 25 * 60_000, "tool": "painter" },
        { "type": "file", "kind": "document", "name": "quarterly-summary.md", "path": p("quarterly-summary.md"), "bytes": 4_210, "canOpen": true, "at": now - 3 * 3_600_000, "tool": "write_file" },
        { "type": "file", "kind": "audio", "name": "theme.wav", "path": p("theme.wav"), "bytes": 5_300_000, "canOpen": true, "at": now - 26 * 3_600_000, "tool": "song", "title": "Harbour theme" },
        { "type": "file", "kind": "model", "name": "bracket.stl", "path": p("bracket.stl"), "bytes": 184_000, "canOpen": true, "at": now - 4 * 86_400_000, "tool": "parts3d" },
        { "type": "file", "kind": "file", "name": "build.ps1", "path": p("build.ps1"), "bytes": 900, "canOpen": false, "at": now - 9 * 86_400_000, "tool": "write_file" },
        { "type": "file", "kind": "image", "name": "logo-draft.png", "path": p("logo-draft.png"), "bytes": 830_000, "canOpen": true, "at": now - 16 * 86_400_000, "tool": "painter" }
    ]);
    let refs = Arc::new(Mutex::new(vec![
        json!({ "id": "a1b2c3d4", "name": "Captain Mara", "kind": "character", "notes": "Red coat, brass buttons", "file": "a1b2c3d4.png", "added": "2026-11-28", "width": 640, "height": 800, "turn": 1 }),
        json!({ "id": "b2c3d4e5", "name": "Navigator", "kind": "character", "notes": "", "file": "b2c3d4e5.png", "added": "2026-11-30", "width": 640, "height": 800, "turn": 1 }),
        json!({ "id": "c3d4e5f6", "name": "Harbour at dusk", "kind": "scene", "notes": "", "file": "c3d4e5f6.png", "added": "2026-12-01", "width": 1200, "height": 700, "turn": 1, "seen": "A small harbour at dusk with fishing boats and warm lights along the quay." }),
        json!({ "id": "d4e5f6a7", "name": "Ink wash", "kind": "style", "notes": "Loose brush strokes", "file": "d4e5f6a7.png", "added": "2026-12-02", "width": 800, "height": 800, "turn": 1 }),
        json!({ "id": "e5f6a7b8", "name": "Chat picture 2026-12-05 14:10", "kind": "chat", "notes": "", "file": "e5f6a7b8.png", "added": "2026-12-05", "width": 900, "height": 600, "turn": 1 })
    ]));
    let pics: Arc<Vec<(&str, Vec<u8>)>> = Arc::new(vec![
        ("a1b2c3d4", png(160, 200, [176, 62, 48], [240, 196, 120])),
        ("b2c3d4e5", png(160, 200, [40, 70, 110], [150, 180, 200])),
        ("c3d4e5f6", png(300, 175, [30, 40, 90], [235, 150, 80])),
        ("d4e5f6a7", png(200, 200, [230, 228, 220], [60, 60, 64])),
        ("e5f6a7b8", png(225, 150, [70, 120, 80], [200, 220, 170])),
        ("harbour", png(320, 200, [30, 40, 90], [235, 150, 80])),
        ("logo", png(200, 200, [224, 168, 78], [40, 30, 20])),
    ]);
    // Instant file search's index: a few names in the test folder, matched by the letters in order.
    let index: Arc<Vec<(String, String, bool)>> = Arc::new(vec![
        (p("quarterly-summary.md"), "quarterly-summary.md".into(), false),
        (p("build.ps1"), "build.ps1".into(), false),
        (dir.to_string_lossy().to_string(), dir.file_name().unwrap().to_string_lossy().to_string(), true),
        (p("harbour-at-dusk.png"), "harbour-at-dusk.png".into(), false),
    ]);
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (seen, refs, pics, index) = (seen2.clone(), refs.clone(), pics.clone(), index.clone());
            let made = made.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                if r.read_line(&mut first).is_err() { return; }
                let (mut len, mut bob) = (0usize, false);
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).is_err() || h.trim().is_empty() { break; }
                    let lower = h.to_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") { len = v.trim().parse().unwrap_or(0); }
                    if lower.starts_with("x-bob: 1") { bob = true; }
                }
                let mut body = vec![0u8; len];
                let _ = r.read_exact(&mut body);
                let mut parts = first.split_whitespace();
                let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
                let path = target.split('?').next().unwrap_or("").to_string();
                if method == "POST" && !bob { return json_reply(&mut s, 403, &json!({ "error": "missing header" })); }
                if method == "GET" { seen.lock().unwrap().gets.push(target.clone()); }
                let pic = |k: &str| pics.iter().find(|x| x.0 == k).map(|x| x.1.clone());
                match (method.as_str(), path.as_str()) {
                    ("GET", "/api/made") => json_reply(&mut s, 200, &made),
                    ("GET", "/api/core/find-files") => {
                        let q = query(&target, "q").to_lowercase();
                        let fits = |name: &str| { let mut it = name.to_lowercase().into_bytes().into_iter(); q.bytes().filter(|b| *b != b' ').all(|c| it.any(|x| x == c)) };
                        let results: Vec<Value> = if q.trim().is_empty() { vec![] } else {
                            index.iter().filter(|(_, n, _)| fits(n)).map(|(path, name, folder)| json!({ "path": path, "name": name, "folder": folder, "size": 4210, "changed": now - 3_600_000 })).collect()
                        };
                        json_reply(&mut s, 200, &json!({ "index": { "on": true, "building": false, "rows": 48213, "builtAt": now - 60_000 }, "results": results, "matched": results.len(), "typos": false }))
                    }
                    ("GET", "/api/refs") => {
                        let l: Vec<Value> = refs.lock().unwrap().iter().map(|r| { let mut r = r.clone(); r["url"] = json!(format!("/refs/{}", r["file"].as_str().unwrap())); r }).collect();
                        json_reply(&mut s, 200, &Value::Array(l))
                    }
                    ("GET", p) if p.starts_with("/refs/") => match pic(p[6..].trim_end_matches(".png")) {
                        Some(b) => reply(&mut s, 200, "image/png", &b), None => json_reply(&mut s, 404, &json!({ "error": "not found" })),
                    },
                    // No thumbnail service for the logo (as without one on the brain): the page falls back to the file.
                    ("GET", "/api/thumb") => {
                        let f = query(&target, "path");
                        if f.ends_with("harbour-at-dusk.png") { reply(&mut s, 200, "image/png", &pic("harbour").unwrap()) } else { json_reply(&mut s, 404, &json!({ "error": "not found" })) }
                    }
                    ("GET", "/api/file") => {
                        let f = query(&target, "path");
                        let k = if f.ends_with("harbour-at-dusk.png") { "harbour" } else if f.ends_with("logo-draft.png") { "logo" } else { "" };
                        match pic(k) { Some(b) => reply(&mut s, 200, "image/png", &b), None => json_reply(&mut s, 404, &json!({ "error": "not found" })) }
                    }
                    ("GET", "/api/file/peek") => json_reply(&mut s, 200, &json!({ "ok": true, "name": "quarterly-summary.md", "text": "# Quarterly summary\n\nRevenue rose 12% on the quarter.\n\n- Three new customers\n- Support backlog cleared\n", "cut": true, "bytes": 4210 })),
                    ("POST", "/api/refs") => {
                        let (name, kind) = (query(&target, "name"), query(&target, "kind"));
                        seen.lock().unwrap().uploads.push((name.clone(), kind.clone(), body.len()));
                        if body.is_empty() { return json_reply(&mut s, 400, &json!({ "error": "That picture is empty." })); }
                        let id = format!("f{:07}", refs.lock().unwrap().len());
                        let r = json!({ "id": id, "name": name, "kind": kind, "notes": "", "file": format!("{}.png", id), "added": "2026-12-06" });
                        refs.lock().unwrap().push(r.clone());
                        json_reply(&mut s, 200, &r)
                    }
                    ("POST", "/api/refs/update") => {
                        let b: Value = serde_json::from_slice(&body).unwrap_or_default();
                        seen.lock().unwrap().posts.push((path.clone(), b.clone()));
                        let mut l = refs.lock().unwrap();
                        let name = b["name"].as_str().unwrap_or("").to_string();
                        if l.iter().any(|x| x["id"] != b["id"] && x["name"].as_str().unwrap().eq_ignore_ascii_case(&name)) {
                            return json_reply(&mut s, 400, &json!({ "error": format!("There's already a reference called {}.", name) }));
                        }
                        let Some(r) = l.iter_mut().find(|x| x["id"] == b["id"]) else { return json_reply(&mut s, 400, &json!({ "error": "No such reference." })) };
                        r["name"] = json!(name); r["kind"] = b["kind"].clone(); r["notes"] = b["notes"].clone();
                        let mut out = r.clone(); out["url"] = json!(format!("/refs/{}", out["file"].as_str().unwrap()));
                        json_reply(&mut s, 200, &out)
                    }
                    ("POST", "/api/refs/delete") => {
                        let b: Value = serde_json::from_slice(&body).unwrap_or_default();
                        seen.lock().unwrap().posts.push((path.clone(), b.clone()));
                        let mut l = refs.lock().unwrap();
                        let before = l.len();
                        l.retain(|x| x["id"] != b["id"]);
                        json_reply(&mut s, 200, &json!({ "removed": l.len() < before }))
                    }
                    _ => json_reply(&mut s, 404, &json!({ "error": "not found" })),
                }
            });
        }
    });
    Fake { port, seen }
}

/// Opening files, recorded instead of done.
#[derive(Default)]
struct Recorder { calls: Mutex<Vec<(bool, PathBuf)>> }
impl Shell for Recorder {
    fn open(&self, p: &Path) -> Result<(), String> { self.calls.lock().unwrap().push((false, p.to_path_buf())); Ok(()) }
    fn reveal(&self, p: &Path) -> Result<(), String> { self.calls.lock().unwrap().push((true, p.to_path_buf())); Ok(()) }
}

// One renderer for the whole run: textures egui sends once (icons, pictures) must reach the renderer that draws them.
struct Window { page: FilesPage, cx: Ctx, replies: Receiver<Reply>, egui: egui::Context, r: egui_software_backend::EguiSoftwareRender }

impl Window {
    fn new(port: u16, shell: Arc<Recorder>) -> Self {
        let (cx, replies) = Ctx::new(Brain::new(port), || {});
        let egui = egui::Context::default();
        lightsmith_ui::install(&egui, lightsmith_ui::tokens::Theme::dark());
        let r = egui_software_backend::EguiSoftwareRender::new(egui_software_backend::ColorFieldOrder::Rgba);
        let mut w = Window { page: FilesPage::with_shell(shell), cx, replies, egui, r };
        w.page.start(&mut w.cx);
        w
    }

    fn frame(&mut self) {
        while let Ok(r) = self.replies.try_recv() { if r.page == self.page.id() { self.page.on_reply(r, &mut self.cx); } }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1100.0, 720.0))), ..Default::default() };
        let (page, cx) = (&mut self.page, &mut self.cx);
        let out = self.egui.run_ui(input, |ui| { egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx)); });
        let mut px = [[0u8; 4]; 1];
        self.r.render(&mut egui_software_backend::BufferMutRef::new(&mut px, 1, 1), &[], &out.textures_delta, out.pixels_per_point);
    }

    fn until(&mut self, what: &str, ok: impl Fn(&FilesPage) -> bool) {
        let t = Instant::now();
        while !ok(&self.page) {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {}", what);
            self.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        self.frame();
    }

    /// Frames until every picture on screen has arrived.
    fn settle(&mut self) {
        for _ in 0..300 { self.frame(); std::thread::sleep(Duration::from_millis(10)); }
    }

    fn picture(&mut self, size: egui::Vec2, light: bool, path: &Path) {
        use egui_software_backend::BufferMutRef;
        let theme = if light { lightsmith_ui::tokens::Theme::light() } else { lightsmith_ui::tokens::Theme::dark() };
        lightsmith_ui::install(&self.egui, theme);
        let scale = 2.0;
        let (pw, ph) = ((size.x * scale) as usize, (size.y * scale) as usize);
        let mut buf = vec![[0u8; 4]; pw * ph];
        for _ in 0..6 {
            while let Ok(x) = self.replies.try_recv() { if x.page == self.page.id() { self.page.on_reply(x, &mut self.cx); } }
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), size)), ..Default::default() };
            self.egui.set_pixels_per_point(scale);
            let (page, cx) = (&mut self.page, &mut self.cx);
            let out = self.egui.run_ui(input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(theme.background).inner_margin(egui::Margin::same(24))).show_inside(ui, |ui| page.show(ui, cx));
            });
            let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
            self.r.render(&mut BufferMutRef::new(&mut buf, pw, ph), &prims, &out.textures_delta, out.pixels_per_point);
            std::thread::sleep(Duration::from_millis(30));
        }
        let mut pm = resvg::tiny_skia::Pixmap::new(pw as u32, ph as u32).unwrap();
        for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
        pm.save_png(path).unwrap();
    }
}

struct Dir(PathBuf);
impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

fn home(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("lightsmith-files-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for f in ["harbour-at-dusk.png", "quarterly-summary.md", "theme.wav", "bracket.stl", "build.ps1"] { std::fs::write(d.join(f), b"x").unwrap(); }
    Dir(d)
}

#[test]
fn made_files_list_preview_and_open() {
    let dir = home("made");
    let fake = start(&dir.0);
    let shell = Arc::new(Recorder::default());
    let mut w = Window::new(fake.port, shell.clone());
    w.until("the made list", |p| p.made_load == Load::Ready && p.refs_load == Load::Ready);
    assert_eq!(w.page.made.len(), 6);
    assert_eq!(w.page.made[2].display(), "Harbour theme");

    // Filters and search.
    w.page.made_kind = MadeKind::Image;
    assert_eq!(lightsmith_page_files::model::shown_made(&w.page.made, w.page.made_kind, "").len(), 2);
    w.page.made_kind = MadeKind::All;
    w.page.made_search = "summary".into();
    w.frame();
    w.page.made_search.clear();

    // A document shows the start of its text.
    let doc = w.page.made[1].path.clone();
    w.page.select_made(&doc, &mut w.cx);
    w.until("the preview text", |p| p.peek.as_ref().is_some_and(|x| x.1.is_ok()));
    assert!(w.page.peek.as_ref().unwrap().1.as_ref().unwrap().text.starts_with("# Quarterly summary"));

    // Open and Show in folder go to the system, for this file only.
    w.page.open_made(false);
    w.page.open_made(true);
    assert_eq!(*shell.calls.lock().unwrap(), vec![(false, PathBuf::from(&doc)), (true, PathBuf::from(&doc))]);

    // A script is never opened, only shown in its folder.
    let script = w.page.made[4].path.clone();
    w.page.select_made(&script, &mut w.cx);
    w.page.open_made(false);
    assert!(w.page.notice.as_ref().is_some_and(|n| !n.ok && n.text.contains("Show in folder")));
    assert_eq!(shell.calls.lock().unwrap().len(), 2);

    // A file that has gone since the list was made says so.
    let gone = w.page.made[5].path.clone();
    w.page.select_made(&gone, &mut w.cx);
    w.page.open_made(true);
    assert!(w.page.notice.as_ref().is_some_and(|n| n.text.starts_with("The file is no longer there")));
    assert_eq!(shell.calls.lock().unwrap().len(), 2);

    // Pictures: the thumbnail service where there is one, the file itself where there isn't.
    let img = w.page.made[0].path.clone();
    w.page.select_made(&img, &mut w.cx);
    w.settle();
    let gets = fake.seen.lock().unwrap().gets.clone();
    assert!(gets.iter().any(|g| g.starts_with("/api/thumb?path=") && g.contains("harbour-at-dusk.png")));
    assert!(gets.iter().any(|g| g.starts_with("/api/file?path=") && g.contains("logo-draft.png")), "{gets:?}");
    assert!(w.page.notice.is_none() || w.page.notice.as_ref().unwrap().ok);

    if let Ok(d) = std::env::var("LIGHTSMITH_SHOT_DIR") {
        let d = PathBuf::from(d);
        std::fs::create_dir_all(&d).unwrap();
        w.page.notice = None;
        w.picture(egui::vec2(1100.0, 640.0), false, &d.join("files-made-dark.png"));
        w.page.select_made(&doc, &mut w.cx);
        w.picture(egui::vec2(1100.0, 640.0), true, &d.join("files-made-light.png"));
    }
}

#[test]
fn references_add_edit_and_remove() {
    let dir = home("refs");
    let fake = start(&dir.0);
    let mut w = Window::new(fake.port, Arc::new(Recorder::default()));
    w.page.tab = Tab::Refs;
    w.until("the shelf", |p| p.refs_load == Load::Ready);
    assert_eq!(w.page.refs.len(), 5);
    assert_eq!(w.page.refs[2].detail(), "1200 × 700 px · Added 1 Dec 2026");

    // Add: two pictures picked, one file that isn't a picture skipped, sent as characters.
    let a = dir.0.join("first_mate.png");
    std::fs::write(&a, png(60, 40, [10, 10, 10], [200, 200, 200])).unwrap();
    let b = dir.0.join("lighthouse-keeper.png");
    std::fs::write(&b, png(30, 50, [10, 10, 10], [200, 200, 200])).unwrap();
    w.page.take_files(vec![a, b, dir.0.join("quarterly-summary.md")]);
    assert_eq!(w.page.to_add.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["first mate", "lighthouse keeper"]);
    assert!(w.page.notice.as_ref().is_some_and(|n| n.text.starts_with("1 file was skipped")));
    w.page.add_kind = "character";
    w.page.add_pictures(&mut w.cx);
    w.until("the uploads", |p| p.busy == 0 && p.notice.as_ref().is_some_and(|n| n.ok));
    assert_eq!(w.page.notice.as_ref().unwrap().text, "2 pictures added.");
    let mut up = fake.seen.lock().unwrap().uploads.clone();
    up.sort();
    assert_eq!(up.iter().map(|x| (x.0.as_str(), x.1.as_str())).collect::<Vec<_>>(), vec![("first mate", "character"), ("lighthouse keeper", "character")]);
    assert!(up.iter().all(|x| x.2 > 0));
    w.until("the shelf again", |p| p.refs.len() == 7 && p.refs_load == Load::Ready);

    // Rename to a name that's taken: the brain's refusal in the app's words; then a good one.
    w.page.select_ref("b2c3d4e5");
    w.page.edit.as_mut().unwrap().name = "captain mara".into();
    assert!(w.page.edited());
    w.page.save_ref(&mut w.cx);
    w.until("the refusal", |p| p.busy == 0 && p.notice.is_some());
    assert_eq!(w.page.notice.as_ref().unwrap().text, "A reference named captain mara already exists. Choose another name.");
    let e = w.page.edit.as_mut().unwrap();
    e.name = "Navigator Ines".into();
    e.kind = "object".into();
    e.notes = "Blue scarf".into();
    w.page.save_ref(&mut w.cx);
    w.until("the save", |p| p.busy == 0 && p.notice.as_ref().is_some_and(|n| n.ok));
    let r = w.page.refs.iter().find(|r| r.id == "b2c3d4e5").unwrap();
    assert_eq!((r.name.as_str(), r.kind.as_str(), r.notes.as_str()), ("Navigator Ines", "object", "Blue scarf"));
    assert!(!w.page.edited());

    // Remove asks once, then removes.
    w.page.select_ref("e5f6a7b8");
    w.page.remove_ref(&mut w.cx);
    assert_eq!(w.page.confirm_remove.as_deref(), Some("e5f6a7b8"));
    w.frame();
    assert!(!fake.seen.lock().unwrap().posts.iter().any(|p| p.0 == "/api/refs/delete"));
    w.page.remove_ref(&mut w.cx);
    w.until("the removal", |p| p.busy == 0 && !p.refs.iter().any(|r| r.id == "e5f6a7b8"));
    assert_eq!(w.page.notice.as_ref().unwrap().text, "Chat picture 2026-12-05 14:10 removed.");
    assert!(w.page.edit.is_none());
    let posts = fake.seen.lock().unwrap().posts.clone();
    assert_eq!(posts.last().unwrap(), &("/api/refs/delete".to_string(), json!({ "id": "e5f6a7b8" })));

    // Every picture on the shelf is drawn from the brain's /refs/ address.
    w.settle();
    assert!(fake.seen.lock().unwrap().gets.iter().any(|g| g == "/refs/a1b2c3d4.png"));

    if let Ok(d) = std::env::var("LIGHTSMITH_SHOT_DIR") {
        let d = PathBuf::from(d);
        std::fs::create_dir_all(&d).unwrap();
        w.page.notice = None;
        w.page.select_ref("c3d4e5f6");
        w.settle();
        w.picture(egui::vec2(1100.0, 700.0), false, &d.join("files-refs-dark.png"));
        w.picture(egui::vec2(1100.0, 700.0), true, &d.join("files-refs-light.png"));
    }
}

#[test]
fn a_brain_that_is_not_running_says_so() {
    // A port nothing listens on.
    let port = { let l = TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
    let mut w = Window::new(port, Arc::new(Recorder::default()));
    w.until("the failure", |p| matches!(p.made_load, Load::Failed(_)) && matches!(p.refs_load, Load::Failed(_)));
    assert_eq!(w.page.made_load, Load::Failed("Can't reach the brain. Check that it is running.".into()));
}

#[test]
fn this_computer_finds_files_by_name_as_you_type() {
    let dir = home("computer");
    let fake = start(&dir.0);
    let shell = Arc::new(Recorder::default());
    let mut w = Window::new(fake.port, shell.clone());
    w.page.tab = Tab::Computer;
    // With nothing typed, the index is asked once for its status line.
    w.until("the index status", |p| p.index.is_some());
    assert_eq!(w.page.index.as_ref().unwrap().line(now_ms()), "48,213 files and folders indexed, updated 1 min ago.");
    assert!(w.page.found.is_empty());

    // Typing waits for a pause, then asks with the letters typed (typos and gaps are the index's job).
    w.page.find_query = "qrtsum".into();
    w.page.find_typed = Some(Instant::now());
    w.frame();
    assert!(w.page.find_pending());
    w.until("the matches", |p| p.found_load == Load::Ready && p.found.len() == 1);
    assert_eq!(w.page.found[0].name, "quarterly-summary.md");
    assert!(fake.seen.lock().unwrap().gets.iter().any(|g| g.starts_with("/api/core/find-files?") && g.contains("q=qrtsum")));

    // Open a document; a script is only shown in its folder; a folder opens.
    let doc = w.page.found[0].path.clone();
    w.page.found_sel = Some(doc.clone());
    w.page.open_found(false);
    w.page.find_query = "build".into();
    w.page.find_typed = None;
    w.until("the script", |p| p.found.first().is_some_and(|f| f.name == "build.ps1"));
    let script = w.page.found[0].path.clone();
    w.page.found_sel = Some(script.clone());
    w.page.open_found(false);
    assert_eq!(*shell.calls.lock().unwrap(), vec![(false, PathBuf::from(&doc)), (true, PathBuf::from(&script))]);
    // The same rule for Find anything (Ctrl+K).
    lightsmith_page_files::open_found_path(shell.as_ref(), &dir.0.to_string_lossy(), true).unwrap();
    assert_eq!(shell.calls.lock().unwrap().last().unwrap(), &(false, dir.0.clone()));
    assert!(lightsmith_page_files::open_found_path(shell.as_ref(), &dir.0.join("gone.txt").to_string_lossy(), false).is_err());

    if let Ok(d) = std::env::var("LIGHTSMITH_SHOT_DIR") {
        let d = PathBuf::from(d);
        std::fs::create_dir_all(&d).unwrap();
        w.page.find_query = "s".into();
        w.page.find_typed = None;
        w.until("every match", |p| p.found_load == Load::Ready && p.found.len() >= 4);
        w.page.found_sel = Some(doc.clone());
        w.page.notice = None;
        w.settle();
        w.picture(egui::vec2(1100.0, 640.0), false, &d.join("files-computer-dark.png"));
        w.picture(egui::vec2(1100.0, 640.0), true, &d.join("files-computer-light.png"));
    }
}
