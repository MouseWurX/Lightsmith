// Lightsmith's main window. It owns the navigation rail, the connection to the brain (the Node program, over its local
// API) and the brain's event stream, and hands each frame to the page in front. Pages live in crates/pages/* and implement
// lightsmith_shell::Page; adding one is one line in `pages()`. Find anything (Ctrl+K) lists every page in the rail and
// what each page offers through `Page::finds`, so a new page needs nothing more to be found. F1 opens Help.
//
//   lightsmith [--port 7787] [--light] [--minimized]
//   --minimized is how the Windows task "Lightsmith schedules" opens it.
//   If no brain answers on the port, Lightsmith starts Bob's brain program itself (crates/app/src/host.rs) and stops it on close.
//   LIGHTSMITH_CUBE=1 shows the brain cube at the top of the rail (off by default; drawn on the CPU, about 9% of one
//   core while writing and nothing at rest in our cloud test, unproven on home computers as we have yet to test).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod door;
mod host;

use egui::{CentralPanel, CornerRadius, Frame, Margin, Panel, RichText, Sense, Vec2};
use egui_software_backend::{SoftwareBackend, SoftwareBackendAppConfiguration};
use lightsmith_shell::{Brain, Ctx, Page, Reply, Slot};
use lightsmith_ui::find::{Find, Item};
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, Status};
use bob_quick::cube::Cube;
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use host::{Ask, Host};

fn pages() -> Vec<Box<dyn Page>> {
    vec![
        Box::new(lightsmith_page_chat::ChatPage::new()),
        Box::new(lightsmith_page_activity::ActivityPage::new()),
        Box::new(lightsmith_page_files::FilesPage::new()),
        Box::new(lightsmith_page_lab::LabPage::new()),
        Box::new(lightsmith_page_models::ModelsPage::new()),
        Box::new(lightsmith_page_tools::ToolsPage::new()),
        Box::new(lightsmith_page_tools::RoutinesPage::new()),
        Box::new(lightsmith_page_help::HelpPage::new()),
        Box::new(lightsmith_page_plugins::PluginsPage::new()),
        Box::new(lightsmith_page_settings::SettingsPage::new()),
    ]
}

/// Lightsmith's own port, apart from Bob's 7777, so the window never talks to Bob's brain (the brain's
/// home_find::PORT; a test keeps them the same).
const PORT: u16 = 7787;

struct Opts { port: u16, light: bool, minimized: bool }

fn opts() -> Opts {
    let mut o = Opts { port: std::env::var("LIGHTSMITH_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT), light: false, minimized: false };
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--port" => { if let Some(p) = a.next().and_then(|p| p.parse().ok()) { o.port = p; } }
            "--light" => o.light = true,
            "--minimized" => o.minimized = true,
            _ => {}
        }
    }
    o
}

/// Width of the navigation rail, and of the rail while a page's own menu (the Lab's tools) is in it: the main menu
/// tucked into a strip of `STRIP`, then the page's menu.
const RAIL: f32 = 208.0;
const STRIP: f32 = 72.0;
const RAIL_WITH_MENU: f32 = 308.0;

struct App {
    pages: Vec<Box<dyn Page>>,
    front: usize,
    /// The page drawn last frame, by id: a page that comes to the front again is told (`Page::on_front`).
    shown: Option<&'static str>,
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
    /// Reminders that came due, waiting to be dismissed, oldest first (the `reminder` event).
    reminders: Vec<Value>,
    /// Files and models other Mesh devices offer, and how each copy is going.
    mesh_files: lightsmith_ui::mesh_files::Cards,
    busy: Option<String>,
    /// Why the brain isn't there, when we know.
    trouble: Option<String>,
    events_tx: Sender<Value>,
    ctx: egui::Context,
    find: Find,
    /// The tucked-away main menu was clicked: the rail shows the main pages even though the page in front has its own
    /// menu. Cleared when a page is picked.
    main_menu: bool,
    /// The brain asked for a restart: open again after closing.
    restart: bool,
    door: door::Door,
}

impl App {
    fn new(ctx: &egui::Context, o: &Opts) -> Self {
        lightsmith_ui::install(ctx, if o.light { Theme::light() } else { Theme::dark() });
        if o.minimized { ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)); }
        let brain = Brain::new(o.port);
        let c = ctx.clone();
        let (mut cx, replies) = Ctx::new(brain.clone(), move || c.request_repaint());
        cx.window = Some(ctx.clone());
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
        let app = App { pages: pages(), front: 0, shown: None, cx, replies, events, online: false, started: false, cube, still: false,
            host, asks, questions: vec![], reminders: vec![], mesh_files: Default::default(), busy: None, trouble, events_tx: etx, ctx: ctx.clone(), find: Find::default(), restart: false, door: door::Door::default(), main_menu: false };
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
                Ask::Show => self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                Ask::Quit => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Ask::Restart => { self.restart = true; self.ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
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

    // Reminders that came due, one at a time, in a modal over the window, after any question from the brain.
    fn reminder(&mut self, ui: &mut egui::Ui) {
        if !self.questions.is_empty() { return; }
        let Some(ev) = self.reminders.first() else { return };
        let (title, under) = lightsmith_shell::reminder_words(ev);
        let t = lightsmith_ui::theme_of(ui.ctx());
        let mut done = false;
        egui::Modal::new(egui::Id::new("reminder")).show(ui.ctx(), |ui| {
            ui.set_max_width(440.0);
            lightsmith_ui::widgets::heading(ui, &title);
            if !under.is_empty() { ui.label(RichText::new(&under).size(CAPTION).color(t.muted)); }
            ui.add_space(SPACE[3]);
            let more = self.reminders.len() - 1;
            if more > 0 { ui.label(RichText::new(format!("{more} more after this one")).size(CAPTION).color(t.muted)); ui.add_space(SPACE[2]); }
            if lightsmith_ui::widgets::button(ui, lightsmith_ui::widgets::Kind::Primary, None, "Dismiss").clicked() { done = true; }
        });
        if done { self.reminders.remove(0); }
    }

    // What other Mesh devices send here, in the corner of the window over whichever page is open.
    fn mesh_cards(&mut self, ui: &mut egui::Ui) {
        self.mesh_files.show(ui.ctx());
        for r in std::mem::take(&mut self.mesh_files.out) {
            let base = self.cx.brain.base.clone();
            self.cx.spawn("mesh-files", r.what, move |_| lightsmith_page_settings::wrap(lightsmith_page_settings::client::call(&base, r.method, &r.route, Some(&r.body), "")));
        }
        if let Some(folder) = self.mesh_files.open.take() {
            if let Err(e) = open::that_detached(&folder) { self.cx.status = Some(format!("The folder could not be opened: {e}")); }
        }
    }

    fn pump(&mut self) {
        self.take_asks();
        while let Ok(ev) = self.events.try_recv() {
            match ev.get("type").and_then(|t| t.as_str()) {
                // The pages hear these too (to read again after a gap).
                Some("quick-lost") => self.online = false,
                Some("quick-connected") => { self.online = true; self.trouble = None; self.mesh_files.reconnected(); door::look(&self.cx); }
                // A reminder that came due comes to the front, wherever you are in the app (quiet hours: urgent only;
                // the chat shows every one).
                Some("reminder") => {
                    self.online = true;
                    if lightsmith_shell::reminder_pops_up(&ev) {
                        self.reminders.push(ev.clone());
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                }
                // An offer from another device waits ten minutes for an answer, so it shows over every page.
                Some(t) if t.starts_with("net-file") => {
                    self.online = true;
                    if self.mesh_files.on_event(&ev) { self.ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational)); }
                }
                _ => self.online = true,
            }
            self.cube.on_event(&ev);
            for p in self.pages.iter_mut() { p.on_event(&ev, &mut self.cx); }
        }
        while let Ok(r) = self.replies.try_recv() {
            // Find anything's file results (Instant file search), for the query in the tag.
            if r.page == "find" {
                if let Ok(v) = &r.result { self.find.set_files(&r.tag, v); }
                continue;
            }
            if r.page == "mesh-files" {
                self.mesh_files.answer(&r.tag, lightsmith_page_settings::unwrap(r.result));
                continue;
            }
            if r.page == door::ID {
                if self.door.answer(&r.tag, r.result, &self.cx) { self.start_over(); }
                continue;
            }
            if r.page == "app" {
                // Animation off in the brain's look settings keeps the cube still.
                if let Ok(v) = &r.result { self.still = v.get("still").and_then(|s| s.as_bool()).unwrap_or(false); }
                continue;
            }
            if let Some(p) = self.pages.iter_mut().find(|p| p.id() == r.page) { p.on_reply(r, &mut self.cx); }
        }
    }

    /// Everything Find anything can open right now: each page in the rail, then what each page lists inside it.
    fn find_items(&self) -> Vec<Item> { find_items(&self.pages) }

    /// Brings a page to the front and, for something inside it, hands the page its key.
    fn open_item(&mut self, item: &Item) {
        // A file or folder from Instant file search opens on this computer; the page in front stays.
        if lightsmith_ui::find::is_file(item) {
            if let Err(e) = lightsmith_page_files::open_found_here(&item.key, item.kind == lightsmith_ui::find::FOLDER) { self.cx.status = Some(e); }
            return;
        }
        let Some(i) = self.pages.iter().position(|p| p.id() == item.page) else { return };
        self.front = i;
        self.main_menu = false;
        if !item.key.is_empty() { self.pages[i].open_found(&item.key, &mut self.cx); }
    }

    /// F1: Help, at the topic for the page in front (the start topic when it has none). F1 on Help stays there.
    fn open_help(&mut self) {
        let Some(h) = self.pages.iter().position(|p| p.id() == lightsmith_page_help::ID) else { return };
        let about = self.pages[self.front].id();
        if h != self.front { self.pages[h].open_found(about, &mut self.cx); }
        self.front = h;
    }

    /// Ctrl+K (Cmd+K on a Mac) and F1, taken before any page sees them (a text field would use Ctrl+K itself).
    fn keys(&mut self, ctx: &egui::Context) {
        let (k, f1) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND, egui::Key::K), i.consume_key(egui::Modifiers::NONE, egui::Key::F1)));
        if self.pages[self.front].full_window() { return; }
        if k { if self.find.is_open { self.find.close(); } else { let items = self.find_items(); self.find.open(items); } }
        if f1 && !self.find.is_open { self.open_help(); }
    }

    fn rail(&mut self, ui: &mut egui::Ui) {
        let t = lightsmith_ui::theme_of(ui.ctx());
        let mut pick = None;
        // Find anything, above the pages.
        let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ICON + 2.0 * SPACE[1]), Sense::click());
        let fill = if r.hovered() { t.surface2.gamma_multiply(0.6) } else { egui::Color32::TRANSPARENT };
        ui.painter().rect(rect, CornerRadius::same(RADIUS_CONTROL), fill, egui::Stroke::new(1.0_f32, t.border), egui::StrokeKind::Inside);
        let ic = egui::Rect::from_min_size(rect.min + Vec2::new(SPACE[2], SPACE[1]), Vec2::splat(ICON_SMALL)).translate(Vec2::new(0.0, (ICON - ICON_SMALL) / 2.0));
        if let Some(img) = icon(ui.ctx(), "research", ICON_SMALL, t.muted) { img.paint_at(ui, ic); }
        ui.painter().text(egui::pos2(ic.max.x + SPACE[2], rect.center().y), egui::Align2::LEFT_CENTER, "Find anything", egui::FontId::proportional(BODY), t.muted);
        ui.painter().text(egui::pos2(rect.right() - SPACE[2], rect.center().y), egui::Align2::RIGHT_CENTER, shortcut_text(), egui::FontId::proportional(CAPTION), t.muted);
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { let items = self.find_items(); self.find.open(items); }
        ui.add_space(SPACE[2]);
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
        // A page with its own menu (the Lab) shows that menu here instead of the main pages. The main menu slides
        // back to a strip at the left edge with the start of each name showing; a click anywhere on it brings the
        // main menu back. The page in front stays as it is either way.
        let own = self.pages[self.front].has_side_menu() && !self.main_menu;
        Panel::bottom(if own { "rail-foot-menu" } else { "rail-foot" }).resizable(false).frame(Frame::new()).show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]);
            if !own { for &i in &foot { entry(ui, i, self.pages[i].as_ref(), i == self.front); } }
            if let Some(name) = self.door.entry() {
                let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ICON + 2.0 * SPACE[1]), Sense::click());
                if r.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), t.surface2.gamma_multiply(0.6)); }
                let ic = egui::Rect::from_min_size(rect.min + Vec2::new(SPACE[2], SPACE[1]), Vec2::splat(ICON));
                if let Some(img) = icon(ui.ctx(), self.door.entry_icon(), ICON, t.muted) { img.paint_at(ui, ic); }
                ui.painter().with_clip_rect(rect).text(egui::pos2(ic.max.x + SPACE[2], rect.center().y), egui::Align2::LEFT_CENTER, &name, egui::FontId::proportional(BODY), t.muted);
                if r.on_hover_text(self.door.entry_help()).clicked() { self.door.press(); }
            }
            ui.add_space(SPACE[2]);
            let (word, s) = if self.online { ("Brain connected", Status::Ok) } else if self.host.owns_brain() && self.trouble.is_none() { ("Brain starting", Status::Busy) } else { ("Brain not connected", Status::Warn) };
            badge(ui, s, word);
            if let Some(why) = &self.trouble { ui.label(RichText::new(why).size(CAPTION).color(t.muted)); }
            if let Some(b) = &self.busy { ui.label(RichText::new(b).size(CAPTION).color(t.muted)); }
        });
        let mut back = false;
        if own {
            Panel::left("rail-strip").resizable(false).exact_size(STRIP).frame(Frame::new()).show_inside(ui, |ui| {
                let strip = ui.max_rect();
                let r = ui.interact(strip, ui.id().with("strip"), Sense::click());
                if r.hovered() { ui.painter().rect_filled(strip, CornerRadius::same(RADIUS_CONTROL), t.surface2.gamma_multiply(0.6)); }
                let p = ui.painter_at(strip);
                let row = ICON + 2.0 * SPACE[1];
                // The main pages from the top and the footer pages from the bottom, where they sit in the full menu.
                let foot_top = strip.bottom() - foot.len() as f32 * row;
                let rows = main.iter().enumerate().map(|(n, &i)| (strip.top() + n as f32 * row, i))
                    .chain(foot.iter().enumerate().map(|(n, &i)| (foot_top + n as f32 * row, i)));
                for (top, i) in rows {
                    let ic = egui::Rect::from_min_size(egui::pos2(strip.left() + SPACE[2], top + SPACE[1]), Vec2::splat(ICON));
                    if let Some(img) = icon(ui.ctx(), self.pages[i].icon(), ICON, t.muted) { img.paint_at(ui, ic); }
                    p.text(egui::pos2(ic.max.x + SPACE[2], top + row / 2.0), egui::Align2::LEFT_CENTER, self.pages[i].title(), egui::FontId::proportional(BODY), t.muted);
                }
                // The names fade out into the edge, so the strip reads as the menu tucked away, not cut off.
                let fade = egui::Rect::from_min_max(egui::pos2(strip.right() - SPACE[4], strip.top()), strip.max);
                let mut mesh = egui::Mesh::default();
                let (clear, solid) = (t.surface.gamma_multiply(0.0), t.surface);
                for (pos, c) in [(fade.left_top(), clear), (fade.right_top(), solid), (fade.right_bottom(), solid), (fade.left_bottom(), clear)] { mesh.colored_vertex(pos, c); }
                mesh.add_triangle(0, 1, 2); mesh.add_triangle(0, 2, 3);
                p.add(egui::Shape::mesh(mesh));
                p.vline(strip.right() - 0.5, strip.y_range(), egui::Stroke::new(1.0_f32, t.border));
                back = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Main menu").clicked();
            });
        }
        CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]);
            if own {
                ui.add_space(SPACE[1]);
                let front = self.front;
                let r = ui.available_rect_before_wrap();
                let r = egui::Rect::from_min_max(r.min + Vec2::new(SPACE[2], 0.0), r.max);
                ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| self.pages[front].side_menu(ui, &mut self.cx));
            } else {
                for &i in &main { entry(ui, i, self.pages[i].as_ref(), i == self.front); }
            }
        });
        if back { self.main_menu = true; }
        if let Some(i) = pick { self.front = i; self.main_menu = false; }
    }
}

impl App {
    /// Someone else is in, or the passcode lock closed or opened: every page starts new, so nothing of the one before
    /// stays on the screen, and answers still on their way to the old pages are dropped.
    fn start_over(&mut self) {
        let c = self.ctx.clone();
        let (mut cx, replies) = Ctx::new(self.cx.brain.clone(), move || c.request_repaint());
        cx.window = self.cx.window.clone();
        self.cx = cx;
        self.replies = replies;
        let front = self.pages[self.front].id();
        self.pages = pages();
        self.front = self.pages.iter().position(|p| p.id() == front).unwrap_or(0);
        self.shown = None;
        self.started = false;
        self.reminders.clear();
        self.find = Find::default();
        door::look(&self.cx);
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
    fn on_exit(&mut self, _ctx: &egui::Context) {
        self.host.stop();
        // Open again once the brain has stopped, with the same arguments (the Restart button after a freeze).
        if self.restart {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn();
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut SoftwareBackend) {
        // The passcode lock: nothing else is drawn, and no page starts, until a passcode opens it.
        let shut = lightsmith_shell::lock::locked(&self.cx.brain.base);
        if shut != self.door.is_shut() {
            self.door.set_shut(shut);
            self.start_over();
        }
        if shut {
            self.pump();
            CentralPanel::default().frame(Frame::new().fill(lightsmith_ui::theme_of(ui.ctx()).background)).show_inside(ui, |ui| self.door.lock_screen(ui, &self.cx));
            self.question(ui);
            return;
        }
        if !self.started {
            self.started = true;
            for p in self.pages.iter_mut() { p.start(&mut self.cx); }
            // Pages made new while the brain is there (start_over) are told so: the event itself went to the old ones.
            if self.online {
                let ev = serde_json::json!({ "type": "quick-connected" });
                for p in self.pages.iter_mut() { p.on_event(&ev, &mut self.cx); }
            }
            if self.cube.is_on() { self.cx.spawn("app", "look", |b| b.get("/api/look")); }
        }
        self.pump();
        self.keys(ui.ctx());
        self.cx.status = None;
        let t = lightsmith_ui::theme_of(ui.ctx());
        // A page in front that claims the whole window (first-run setup) hides the rail; so does a page elsewhere
        // that claims it, which is brought to the front.
        if let Some(i) = self.pages.iter().position(|p| p.full_window()) { self.front = i; }
        let full = self.pages[self.front].full_window();
        let own_menu = self.pages[self.front].has_side_menu() && !self.main_menu;
        // Each layout has its own panel ids, so neither inherits the other's remembered size.
        if !full { Panel::left(if own_menu { "rail-menu" } else { "rail" }).resizable(false).exact_size(if own_menu { RAIL_WITH_MENU } else { RAIL })
            .frame(Frame::new().fill(t.surface).inner_margin(Margin::same(SPACE[2] as i8)))
            .show_inside(ui, |ui| { ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]); self.rail(ui); }); }
        let id = self.pages[self.front].id();
        if self.shown != Some(id) {
            if self.shown.is_some() { let front = self.front; self.pages[front].on_front(&mut self.cx); }
            // Settings may have changed who shares this computer.
            door::look(&self.cx);
            self.shown = Some(id);
        }
        CentralPanel::default().frame(Frame::new().fill(t.background).inner_margin(Margin::same(SPACE[4] as i8)))
            .show_inside(ui, |ui| { let front = self.front; self.pages[front].show(ui, &mut self.cx); });
        self.mesh_cards(ui);
        self.door.show(ui.ctx(), &self.cx);
        self.question(ui);
        self.reminder(ui);
        if let Some(item) = self.find.show(ui.ctx()) { self.open_item(&item); }
        // While Find anything is open: ask the file index once typing pauses.
        if let Some(q) = self.find.wants_files(std::time::Instant::now()) {
            self.find.asked = q.clone();
            let path = format!("/api/core/find-files?limit={}&q={}", lightsmith_ui::find::FILES_MAX, lightsmith_page_files::pics::enc(&q));
            self.cx.spawn("find", q, move |b| b.get(&path));
        } else if self.find.pending() {
            ui.ctx().request_repaint_after(lightsmith_ui::find::PAUSE);
        }
        self.apply_rail_changes();
        if let Some(id) = self.cx.go_to.take() {
            if let Some(i) = self.pages.iter().position(|p| p.id() == id) { self.front = i; self.main_menu = false; }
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

/// Find anything's list: each page by its title, then each page's own `finds`, in rail order.
fn find_items(pages: &[Box<dyn Page>]) -> Vec<Item> {
    let mut out: Vec<Item> = pages.iter().map(|p| Item::page(p.id(), p.title(), p.words())).collect();
    for p in pages {
        out.extend(p.finds().into_iter().map(|f| Item { label: f.label, kind: f.kind.into(), words: f.words, page: p.id().into(), key: f.key }));
    }
    out
}

/// The Find anything shortcut as this system writes it.
fn shortcut_text() -> &'static str { if cfg!(target_os = "macos") { "Cmd+K" } else { "Ctrl+K" } }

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
    fn find_anything_lists_every_page_and_what_is_inside_them() {
        let ps = pages();
        let items = find_items(&ps);
        // Every page, including any added to pages() later, by its own title.
        for p in &ps { assert!(items.iter().any(|i| i.kind == "Page" && i.page == p.id() && i.label == p.title()), "page {} missing", p.id()); }
        // Settings and Help add what is inside them.
        assert!(items.iter().any(|i| i.kind == "Setting" && i.page == "settings" && i.label == "Web search"));
        assert!(items.iter().any(|i| i.kind == "Help" && i.page == "help" && i.key == "find"));
        // An old Bob name finds the new setting.
        let hit = lightsmith_ui::find::rank(&items, "thinking bubble", 3);
        assert_eq!(hit[0].label, "Show reasoning");
        // Pages come first.
        assert_eq!(lightsmith_ui::find::rank(&items, "settings", 1)[0].kind, "Page");
    }
    #[test]
    fn the_window_looks_on_lightsmiths_own_port_not_bobs() {
        assert_eq!(PORT, lightsmith_brain::home_find::PORT);
        assert_ne!(PORT, lightsmith_brain::home_find::BOB_PORT);
    }

    #[test]
    fn the_window_icon_decodes_to_a_square_picture() {
        let i = window_icon().expect("app icon");
        assert_eq!((i.width, i.height), (256, 256));
        assert_eq!(i.rgba.len(), 256 * 256 * 4);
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

/// The app icon for the window's title bar and the taskbar. The same picture sits in the exe (build.rs) and the
/// installer; all of them come from app/assets/lightsmith.svg.
fn window_icon() -> Option<std::sync::Arc<egui::IconData>> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(include_bytes!("../assets/lightsmith-256.png").as_slice()));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    (info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight)
        .then(|| std::sync::Arc::new(egui::IconData { rgba: buf, width: info.width, height: info.height }))
}

fn main() {
    let o = opts();
    let cfg = SoftwareBackendAppConfiguration::new()
        .inner_size(Some(egui::vec2(1180.0, 780.0)))
        .min_inner_size(Some(egui::vec2(720.0, 480.0)))
        .title(Some("Lightsmith".to_string()))
        .icon(window_icon());
    if let Err(e) = egui_software_backend::run_app_with_software_backend(cfg, move |ctx| App::new(&ctx, &o)) {
        eprintln!("Lightsmith couldn't open a window: {:?}", e);
        std::process::exit(1);
    }
}
