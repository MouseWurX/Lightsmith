// The page as the main window runs it (app/src/main.rs), with no window: events and answers are pumped into it and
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
        page.tick(&self.egui, cx);
        let _ = self.egui.run_ui(input, |ui| { egui::CentralPanel::default().show_inside(ui, |ui| page.show(ui, cx)); });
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