// Lightsmith's main window. It owns the navigation rail, the connection to the brain (the Node program, over its local
// API) and the brain's event stream, and hands each frame to the page in front. Pages live in pages/* and implement
// lightsmith_shell::Page; adding one is one line in `pages()`.
//
//   lightsmith [--port 7777] [--light] [--hidden]
//   --hidden: start in the tray (Launch at startup uses it); without a tray, the window opens as usual.
//   If no brain answers on the port, Lightsmith starts Bob's brain program itself (app/src/host.rs) and stops it on close.
//   LIGHTSMITH_CUBE=1 shows the brain cube at the top of the rail (off by default; drawn on the CPU, about 9% of one
//   core while writing and nothing at rest in our cloud test, unproven on home computers as we have yet to test).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod desktop;
mod host;

use egui::{CentralPanel, CornerRadius, Frame, Margin, Panel, RichText, Sense, Vec2};
use egui_software_backend::{SoftwareBackend, SoftwareBackendAppConfiguration};
use lightsmith_shell::{Brain, Ctx, Page, Reply, Slot};
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, Status};
use bob_quick::cube::Cube;
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use desktop::Desktop;
use host::{Ask, Host};
use lightsmith_shell::LocalPrefs;

fn pages() -> Vec<Box<dyn Page>> {
    vec![
        Box::new(lightsmith_page_chat::ChatPage::new()),
        Box::new(lightsmith_page_lab::LabPage::new()),
        Box::new(lightsmith_page_plugins::PluginsPage::new()),
        Box::new(lightsmith_page_settings::SettingsPage::new()),
        // Data tools: opened from Settings (not in the rail); also the lock screen while the passcode lock is on.
        Box::new(lightsmith_page_data::DataPage::new()),
    ]
}

struct Opts { port: u16, light: bool, hidden: bool }

fn opts() -> Opts {
    let mut o = Opts { port: std::env::var("BOB_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(7777), light: false, hidden: false };
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--port" => { if let Some(p) = a.next().and_then(|p| p.parse().ok()) { o.port = p; } }
            "--light" => o.light = true,
            "--hidden" => o.hidden = true,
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
    host: Arc<Host>,
    asks: Receiver<Ask>,
    /// Questions from the brain waiting for a button, oldest first.
    questions: Vec<Ask>,
    busy: Option<String>,
    /// Why the brain isn't there, when we know.
    trouble: Option<String>,
    events_tx: Sender<Value>,
    ctx: egui::Context,
    /// Notifications, the tray, the global shortcut and launch at startup (desktop/).
    desktop: Desktop,
}

impl App {
    fn new(ctx: &egui::Context, o: &Opts) -> Self {
        lightsmith_ui::install(ctx, if o.light { Theme::light() } else { Theme::dark() });
        let brain = Brain::new(o.port);
        let c = ctx.clone();
        let (mut cx, replies) = Ctx::new(brain.clone(), move || c.request_repaint());
        // The real prefs.json, shared by the settings page and the window's own switches.
        cx.prefs = LocalPrefs::shared();
        let w = ctx.clone();
        let desktop = Desktop::new(cx.prefs.clone(), move || w.request_repaint(), o.hidden);
        let mut cube = Cube::new();
        cube.set_on(cube_wanted(std::env::var("LIGHTSMITH_CUBE").ok().as_deref()));
        let (etx, events) = channel();
        let host = Host::attached();
        let (atx, asks) = channel();
        let mut trouble = None;
        let mut listen_now = true;
        if !host::brain_up(o.port) {
            let (c, h) = (ctx.clone(), host.clone());
            match host::start(&host, atx, move || c.request_repaint(), move |k, v| outside(&h, k, v)) {
                Ok(()) => listen_now = false, // listen once the brain says its port
                Err(e) => trouble = Some(e),
            }
        }
        let app = App { pages: pages(), front: 0, cx, replies, events, online: false, started: false, cube, still: false,
            host, asks, questions: vec![], busy: None, trouble, events_tx: etx, ctx: ctx.clone(), desktop };
        if listen_now { app.listen(); }
        app
    }

    // One event stream for the pages and the cube (the cube's extra events ride on the same stream).
    fn listen(&self) {
        let c = self.ctx.clone();
        self.cx.brain.clone().listen_at(self.cube.events_path(), self.events_tx.clone(), move || c.request_repaint());
    }

    fn take_asks(&mut self) {
        while let Ok(a) = self.asks.try_recv() {
            match a {
                Ask::Port(p) => {
                    self.cx.brain = Brain::new(p);
                    self.trouble = None;
                    self.listen();
                    // The look (for the cube's stillness) can be read now.
                    if self.cube.is_on() { self.cx.spawn("app", "look", |b| b.get("/api/look")); }
                }
                Ask::Message { .. } | Ask::Problem(_) => self.questions.push(a),
                Ask::Busy(t) => self.busy = Some(t),
                Ask::BusyDone => self.busy = None,
                Ask::Show => self.desktop.show(&self.ctx),
                Ask::Quit => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Ask::Stopped => { self.online = false; self.trouble = Some("The brain program stopped.".into()); }
            }
        }
    }

    // The brain's questions, one at a time, in a modal over the window.
    fn question(&mut self, ui: &mut egui::Ui) {
        let Some(q) = self.questions.first().cloned() else { return };
        let t = lightsmith_ui::theme_of(ui.ctx());
        let mut done = false;
        egui::Modal::new(egui::Id::new("brain-question")).show(ui.ctx(), |ui| {
            ui.set_max_width(440.0);
            match &q {
                Ask::Message { id, title, text, buttons, .. } => {
                    lightsmith_ui::widgets::heading(ui, title);
                    ui.label(RichText::new(text).color(t.text));
                    ui.add_space(SPACE[3]);
                    ui.horizontal(|ui| {
                        for (i, b) in buttons.iter().enumerate() {
                            let kind = if i == 0 { lightsmith_ui::widgets::Kind::Primary } else { lightsmith_ui::widgets::Kind::Secondary };
                            if lightsmith_ui::widgets::button(ui, kind, None, b).clicked() { self.host.answer(id, Value::from(i)); done = true; }
                        }
                    });
                }
                Ask::Problem(text) => {
                    lightsmith_ui::widgets::heading(ui, "Lightsmith can't continue");
                    ui.label(RichText::new(text).color(t.text));
                    ui.add_space(SPACE[3]);
                    if lightsmith_ui::widgets::button(ui, lightsmith_ui::widgets::Kind::Primary, None, "Close").clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        done = true;
                    }
                }
                _ => done = true,
            }
        });
        if done { self.questions.remove(0); }
    }

    fn pump(&mut self) {
        self.take_asks();
        let active = self.ctx.input(|i| i.viewport().focused.unwrap_or(true) && i.viewport().minimized != Some(true));
        while let Ok(ev) = self.events.try_recv() {
            match ev.get("type").and_then(|t| t.as_str()) {
                // The pages hear these too (to read again after a gap).
                Some("quick-lost") => self.online = false,
                Some("quick-connected") => { self.online = true; self.trouble = None; self.desktop.connected(&mut self.cx); }
                _ => self.online = true,
            }
            self.desktop.on_event(&ev, active);
            self.cube.on_event(&ev);
            for p in self.pages.iter_mut() { p.on_event(&ev, &mut self.cx); }
        }
        while let Ok(r) = self.replies.try_recv() {
            if r.page == "app" {
                if self.desktop.on_reply(&r) { continue; }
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
            let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ICON + 2.0 * SPACE[1]), Sense::click());
            let hover = r.hovered() && !front;
            let fill = if hover { t.surface2.gamma_multiply(0.6) } else { fill };
            ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), fill);
            let ic = egui::Rect::from_min_size(rect.min + Vec2::new(SPACE[2], SPACE[1]), Vec2::splat(ICON));
            if let Some(img) = icon(ui.ctx(), p.icon(), ICON, tint) { img.paint_at(ui, ic); }
            ui.painter().text(egui::pos2(ic.max.x + SPACE[2], rect.center().y), egui::Align2::LEFT_CENTER, p.title(), egui::FontId::proportional(BODY), tint);
            if r.clicked() { pick = Some(i); }
        };
        // Footer group (Plugins, Settings) and the brain's status pinned to the bottom, the main pages from the top.
        let foot: Vec<usize> = (0..self.pages.len()).filter(|&i| self.pages[i].slot() == Slot::Footer).collect();
        let main: Vec<usize> = (0..self.pages.len()).filter(|&i| self.pages[i].slot() == Slot::Main).collect();
        Panel::bottom("rail-foot").resizable(false).frame(Frame::new()).show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]);
            for &i in &foot { entry(ui, i, self.pages[i].as_ref(), i == self.front); }
            ui.add_space(SPACE[2]);
            let (word, s) = if self.online { ("Brain connected", Status::Ok) } else if self.host.owns_brain() && self.trouble.is_none() { ("Brain starting", Status::Busy) } else { ("Brain not connected", Status::Warn) };
            badge(ui, s, word);
            if let Some(why) = &self.trouble { ui.label(RichText::new(why).size(CAPTION).color(t.muted)); }
            if let Some(b) = &self.busy { ui.label(RichText::new(b).size(CAPTION).color(t.muted)); }
            if let Some(n) = &self.desktop.note { ui.label(RichText::new(n).size(CAPTION).color(t.muted)); }
        });
        CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]);
            for &i in &main { entry(ui, i, self.pages[i].as_ref(), i == self.front); }
        });
        if let Some(i) = pick { self.front = i; }
    }
}

impl App {
    /// Another person signed in, or the lock opened: every page starts again from the brain, so nothing of the one
    /// before stays on screen. Installed plugins put their pages back when the Plugins page starts.
    fn restart_pages(&mut self) {
        self.pages = pages();
        for p in self.pages.iter_mut() { p.start(&mut self.cx); }
        self.front = 0;
    }

    /// Plugin pages coming and going (Ctx::add_pages / remove_pages), applied between frames.
    fn apply_rail_changes(&mut self) {
        let front_id = self.pages[self.front].id();
        for id in std::mem::take(&mut self.cx.remove_pages) {
            self.pages.retain(|p| !(p.removable() && p.id() == id));
        }
        let mut added = std::mem::take(&mut self.cx.add_pages);
        for mut p in added.drain(..) {
            if self.pages.iter().any(|q| q.id() == p.id()) { continue; }
            p.start(&mut self.cx);
            let at = self.pages.iter().position(|q| q.slot() == Slot::Footer).unwrap_or(self.pages.len());
            self.pages.insert(at, p);
        }
        self.front = self.pages.iter().position(|p| p.id() == front_id)
            .or_else(|| self.pages.iter().position(|p| p.id() == "plugins")).unwrap_or(0);
    }
}

impl egui_software_backend::App for App {
    fn on_exit(&mut self, _ctx: &egui::Context) { self.host.stop(); }

    /// With the tray up, the close button hides the window and Lightsmith keeps running ("Keep running in the tray").
    fn on_close_requested(&mut self, ctx: &egui::Context) -> bool { self.desktop.close_requested(ctx) }

    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut SoftwareBackend) {
        if !self.started {
            self.started = true;
            self.desktop.start(&mut self.cx);
            for p in self.pages.iter_mut() { p.start(&mut self.cx); }
            if self.cube.is_on() { self.cx.spawn("app", "look", |b| b.get("/api/look")); }
        }
        self.pump();
        self.cx.status = None;
        let t = lightsmith_ui::theme_of(ui.ctx());
        // A page in front that claims the whole window (first-run setup) hides the rail; so does a page elsewhere
        // that claims it, which is brought to the front.
        if let Some(i) = self.pages.iter().position(|p| p.full_window()) { self.front = i; }
        let full = self.pages[self.front].full_window();
        if !full { Panel::left("rail").resizable(false).exact_size(208.0)
            .frame(Frame::new().fill(t.surface).inner_margin(Margin::same(SPACE[2] as i8)))
            .show_inside(ui, |ui| { ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]); self.rail(ui); }); }
        for p in self.pages.iter_mut() { p.tick(ui.ctx(), &mut self.cx); }
        CentralPanel::default().frame(Frame::new().fill(t.background).inner_margin(Margin::same(SPACE[4] as i8)))
            .show_inside(ui, |ui| { let front = self.front; self.pages[front].show(ui, &mut self.cx); });
        self.question(ui);
        if self.desktop.frame(ui.ctx(), &mut self.cx) { ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close); }
        self.cx.saved.clear();
        self.apply_rail_changes();
        if std::mem::take(&mut self.cx.restart_pages) { self.restart_pages(); }
        if let Some(id) = self.cx.go_to.take() {
            if let Some(i) = self.pages.iter().position(|p| p.id() == id) { self.front = i; }
        }
    }
}

/// What the brain asks of the computer outside the window: open a file or link, show a file in its folder, copy text,
/// or pick a file or folder (answered to the brain later, so the window keeps drawing meanwhile).
fn outside(host: &Arc<Host>, what: &str, v: &str) {
    match what {
        "open" | "url" => { let _ = open::that_detached(v); }
        "reveal" => {
            let p = std::path::Path::new(v);
            let _ = open::that_detached(p.parent().unwrap_or(p));
        }
        "copy" => { if let Ok(mut c) = arboard::Clipboard::new() { let _ = c.set_text(v.to_string()); } }
        "pick-file" | "pick-folder" => {
            let Ok(m) = serde_json::from_str::<Value>(v) else { return };
            let (host, folder) = (host.clone(), what == "pick-folder");
            std::thread::spawn(move || {
                let mut d = rfd::FileDialog::new();
                if let Some(t) = m.get("title").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) { d = d.set_title(t); }
                if !folder {
                    for f in m.get("filters").and_then(|f| f.as_array()).cloned().unwrap_or_default() {
                        let name = f.get("name").and_then(|n| n.as_str()).unwrap_or("Files").to_string();
                        let ext: Vec<String> = f.get("extensions").and_then(|e| e.as_array()).map(|a| a.iter().filter_map(|e| e.as_str().map(String::from)).collect()).unwrap_or_default();
                        if !ext.is_empty() { d = d.add_filter(name, &ext); }
                    }
                }
                let picked = if folder { d.pick_folder() } else { d.pick_file() };
                host.answer(&m["id"], Value::from(picked.map(|p| p.to_string_lossy().to_string()).unwrap_or_default()));
            });
        }
        _ => {}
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
