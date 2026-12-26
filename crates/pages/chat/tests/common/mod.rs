// The page as the main window runs it (crates/app/src/main.rs), with no window: events and answers are pumped into it and
// each frame is drawn headless, so the drawing code runs as well. Also draws pictures of it on the CPU.
#![allow(dead_code)]
use lightsmith_page_chat::ChatPage;
use lightsmith_shell::{Brain, Ctx, Page, Reply};
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub struct Window { pub page: ChatPage, pub cx: Ctx, replies: Receiver<Reply>, events: Receiver<Value>, pub egui: egui::Context }

impl Window {
    pub fn new(port: u16) -> Self {
        let brain = Brain::new(port);
        let (cx, replies) = Ctx::new(brain.clone(), || {});
        let (tx, events) = channel();
        brain.listen(tx, || {});
        let egui = egui::Context::default();
        lightsmith_ui::install(&egui, lightsmith_ui::tokens::Theme::dark());
        let mut w = Window { page: ChatPage::new(), cx, replies, events, egui };
        w.page.start(&mut w.cx);
        w
    }

    /// One frame, as the window does it: events, then answers, then drawing.
    pub fn frame(&mut self) {
        while let Ok(ev) = self.events.try_recv() { self.page.on_event(&ev, &mut self.cx); }
        while let Ok(r) = self.replies.try_recv() { if r.page == self.page.id() { self.page.on_reply(r, &mut self.cx); } }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1000.0, 760.0))), ..Default::default() };
        let (page, cx) = (&mut self.page, &mut self.cx);
        let _ = self.egui.run_ui(input, |ui| { egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx)); });
    }

    /// A frame with these pointer events, and where each piece of text was drawn.
    fn pointed(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1000.0, 760.0))), events, ..Default::default() };
        let (page, cx) = (&mut self.page, &mut self.cx);
        let out = self.egui.run_ui(input, |ui| { egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx)); });
        fn walk(s: &egui::Shape, to: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Text(t) => to.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, to)),
                _ => {}
            }
        }
        let mut found = vec![];
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
        found
    }

    /// Where the topmost text that is exactly `text` is drawn, with the pointer left where it is.
    pub fn find(&mut self, text: &str) -> Option<egui::Rect> { { self.frame(); self.pointed(vec![]).into_iter().rev().find(|(t, _)| t == text).map(|(_, r)| r) } }

    pub fn hover(&mut self, at: egui::Pos2) { for _ in 0..2 { self.pointed(vec![egui::Event::PointerMoved(at)]); } }

    /// A real click on that text.
    pub fn click(&mut self, text: &str) {
        let at = self.find(text).unwrap_or_else(|| panic!("{text} is not on the page")).center();
        self.click_at(at);
    }

    /// Every piece of text on the page.
    pub fn words(&mut self) -> String { self.pointed(vec![]).into_iter().map(|t| t.0).collect::<Vec<_>>().join("\n") }

    /// Frames enough for the list's waits and slide (each is a 60th of a second to egui).
    pub fn rest(&mut self) { for _ in 0..45 { self.pointed(vec![]); } }

    /// The pointer on the edge of the chat list, until it is out.
    pub fn list_out(&mut self) {
        self.hover(egui::pos2(500.0, 300.0));
        self.hover(egui::pos2(10.0, 300.0));
        self.rest();
        assert!(self.page.list_open);
    }

    pub fn press(&mut self, events: Vec<egui::Event>) { self.pointed(events); }

    pub fn click_at(&mut self, at: egui::Pos2) {
        self.hover(at);
        for pressed in [true, false] { self.pointed(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]); }
        self.frame();
    }

    pub fn until(&mut self, what: &str, ok: impl Fn(&ChatPage) -> bool) {
        let t = Instant::now();
        while !ok(&self.page) {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {}", what);
            self.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        self.frame();
    }

    /// A picture of the page at `size` points, 2 pixels per point, as the window draws it (rail excluded).
    pub fn picture(&mut self, size: egui::Vec2, path: &std::path::Path) {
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