// Lightsmith's main window. It owns the navigation rail, the connection to the brain (the Node program, over its local
// API) and the brain's event stream, and hands each frame to the page in front. Pages live in pages/* and implement
// lightsmith_shell::Page; adding one is one line in `pages()`.
//
//   lightsmith [--port 7777] [--light]
//   LIGHTSMITH_CUBE=1 shows the brain cube at the top of the rail (off by default; drawn on the CPU, about 9% of one
//   core while writing and nothing at rest in our cloud test, unproven on home computers as we have yet to test).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use egui::{CentralPanel, CornerRadius, Frame, Margin, Panel, RichText, Sense, Vec2};
use egui_software_backend::{SoftwareBackend, SoftwareBackendAppConfiguration};
use lightsmith_shell::{Brain, Ctx, Page, Reply, Slot};
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, Status};
use bob_quick::cube::Cube;
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver};

fn pages() -> Vec<Box<dyn Page>> {
    vec![
        Box::new(lightsmith_page_chat::ChatPage::new()),
        Box::new(lightsmith_page_lab::LabPage::new()),
        Box::new(lightsmith_page_plugins::PluginsPage::new()),
        Box::new(lightsmith_page_settings::SettingsPage::new()),
    ]
}

struct Opts { port: u16, light: bool }

fn opts() -> Opts {
    let mut o = Opts { port: std::env::var("BOB_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(7777), light: false };
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--port" => { if let Some(p) = a.next().and_then(|p| p.parse().ok()) { o.port = p; } }
            "--light" => o.light = true,
            _ => {}
        }
    }
    o
}

struct App {
    pages: Vec<Box<dyn Page>>,
    front: usize,
    cx: Ctx,
    replies: Receiver<Reply>,
    events: Receiver<Value>,
    online: bool,
    started: bool,
    cube: Cube,
    still: bool,
}

impl App {
    fn new(ctx: &egui::Context, o: &Opts) -> Self {
        lightsmith_ui::install(ctx, if o.light { Theme::light() } else { Theme::dark() });
        let brain = Brain::new(o.port);
        let c = ctx.clone();
        let (cx, replies) = Ctx::new(brain.clone(), move || c.request_repaint());
        let mut cube = Cube::new();
        cube.set_on(cube_wanted(std::env::var("LIGHTSMITH_CUBE").ok().as_deref()));
        let (tx, events) = channel();
        let c = ctx.clone();
        // One event stream for the pages and the cube (the cube's extra events ride on the same stream).
        brain.listen_at(cube.events_path(), tx, move || c.request_repaint());
        App { pages: pages(), front: 0, cx, replies, events, online: false, started: false, cube, still: false }
    }

    fn pump(&mut self) {
        while let Ok(ev) = self.events.try_recv() {
            self.online = true;
            self.cube.on_event(&ev);
            for p in self.pages.iter_mut() { p.on_event(&ev, &mut self.cx); }
        }
        while let Ok(r) = self.replies.try_recv() {
            if r.page == "app" {
                // Animation off in the brain's look settings keeps the cube still.
                if let Ok(v) = &r.result { self.still = v.get("still").and_then(|s| s.as_bool()).unwrap_or(false); }
                continue;
            }
            if let Some(p) = self.pages.iter_mut().find(|p| p.id() == r.page) { p.on_reply(r, &mut self.cx); }
        }
    }

    fn rail(&mut self, ui: &mut egui::Ui) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let mut pick = None;
        if self.cube.is_on() {
            let h = (ui.available_width() * 0.8).clamp(120.0, 180.0);
            ui.allocate_ui(Vec2::new(ui.available_width(), h), |ui| { self.cube.ui(ui, t.accent, self.still); });
            ui.add_space(SPACE[2]);
        }
        let mut entry = |ui: &mut egui::Ui, i: usize, p: &dyn Page, front: bool| {
            let fill = if front { t.surface2 } else { egui::Color32::TRANSPARENT };
            let tint = if front { t.text } else { t.muted };
            let r = Frame::new().fill(fill).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if let Some(img) = icon(ui.ctx(), p.icon(), ICON, tint) { ui.add(img); }
                        ui.label(RichText::new(p.title()).color(tint));
                    });
                }).response.interact(Sense::click());
            if r.clicked() { pick = Some(i); }
        };
        for (i, p) in self.pages.iter().enumerate().filter(|(_, p)| p.slot() == Slot::Main) { entry(ui, i, p.as_ref(), i == self.front); }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let (word, s) = if self.online { ("Brain connected", Status::Ok) } else { ("Brain not connected", Status::Warn) };
            badge(ui, s, word);
            ui.add_space(SPACE[1]);
            for (i, p) in self.pages.iter().enumerate().filter(|(_, p)| p.slot() == Slot::Footer).collect::<Vec<_>>().into_iter().rev() { entry(ui, i, p.as_ref(), i == self.front); }
        });
        if let Some(i) = pick { self.front = i; }
    }
}

impl egui_software_backend::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut SoftwareBackend) {
        if !self.started {
            self.started = true;
            for p in self.pages.iter_mut() { p.start(&mut self.cx); }
            if self.cube.is_on() { self.cx.spawn("app", "look", |b| b.get("/api/look")); }
        }
        self.pump();
        self.cx.status = None;
        let t = lightsmith_ui::theme_of(ui.ctx());
        Panel::left("rail").resizable(false).exact_size(208.0)
            .frame(Frame::new().fill(t.surface).inner_margin(Margin::same(SPACE[2] as i8)))
            .show_inside(ui, |ui| { ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]); self.rail(ui); });
        CentralPanel::default().frame(Frame::new().fill(t.background).inner_margin(Margin::same(SPACE[4] as i8)))
            .show_inside(ui, |ui| { let front = self.front; self.pages[front].show(ui, &mut self.cx); });
        if let Some(id) = self.cx.go_to.take() {
            if let Some(i) = self.pages.iter().position(|p| p.id() == id) { self.front = i; }
        }
    }
}

/// The cube shows only when LIGHTSMITH_CUBE is exactly "1".
fn cube_wanted(v: Option<&str>) -> bool { v.is_some_and(|v| v.trim() == "1") }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cube_is_off_unless_asked() {
        assert!(!cube_wanted(None));
        assert!(!cube_wanted(Some("0")));
        assert!(!cube_wanted(Some("yes")));
        assert!(cube_wanted(Some("1")));
    }
    #[test]
    fn every_page_has_a_unique_id_and_a_known_icon() {
        let ps = pages();
        let mut ids: Vec<_> = ps.iter().map(|p| p.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ps.len());
        let known = lightsmith_ui::icons::all();
        for p in &ps { assert!(known.iter().any(|(n, _)| *n == p.icon()), "unknown icon {}", p.icon()); }
    }
}

fn main() {
    let o = opts();
    let cfg = SoftwareBackendAppConfiguration::new()
        .inner_size(Some(egui::vec2(1180.0, 780.0)))
        .min_inner_size(Some(egui::vec2(720.0, 480.0)))
        .title(Some("Lightsmith".to_string()));
    if let Err(e) = egui_software_backend::run_app_with_software_backend(cfg, move |ctx| App::new(&ctx, &o)) {
        eprintln!("Lightsmith couldn't open a window: {:?}", e);
        std::process::exit(1);
    }
}
