// Bob's quick view (Dec 1 2026, off by default; README.md): his chat and his ask box drawn by this small
// Rust program (egui, drawn by the processor), with no web engine and no graphics driver, so talking to Bob costs tens of MB instead of a browser's hundreds. It
// talks to his brain over the same local API as his page, so chats, cards and settings are the very same ones.
// Anything bigger (Settings, the Lab, games, cards with lists) opens in full Bob ("Full Bob" button).
//
//   bob-quick [--port 7777] [--ask] [--session main] [--owned]
//   --owned: opened by Bob Light, which talks on our stdin; we close when it's gone.
//   --ask: the small ask box (its own chat "ask-box", on top of other windows; Esc closes it), like public/ask.html.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod look;

use bob_talk::chat::{Chat, Kind};
use look::Pal;
use bob_quick::cube::Cube;
use bob_talk::{lock, net};
use egui_software_backend::{SoftwareBackend, SoftwareBackendAppConfiguration};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver};

struct Opts { port: u16, ask: bool, session: String, owned: bool }

fn opts() -> Opts {
    let mut o = Opts { port: std::env::var("BOB_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(7777), ask: false, session: String::new(), owned: false };
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--port" => { if let Some(p) = a.next().and_then(|p| p.parse().ok()) { o.port = p; } }
            "--ask" => o.ask = true,
            "--owned" => o.owned = true, // opened by Bob Light: close when it does (our stdin ends)
            "--session" => { if let Some(s) = a.next() { o.session = s; } }
            _ => {}
        }
    }
    if o.session.is_empty() { o.session = if o.ask { "ask-box".into() } else { "main".into() }; }
    o
}

// Symbols and emoji the built-in font lacks (Bob writes 🌨️, ✓, ⏳): the computer's own fonts as a fallback, read
// once at start. Black-and-white only (egui draws no colour emoji). Missing files are skipped.
fn add_system_fonts(ctx: &egui::Context, font: &str) {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let candidates = [
        format!("{}\\Fonts\\seguisym.ttf", windir), format!("{}\\Fonts\\seguiemj.ttf", windir),
        "/System/Library/Fonts/Apple Symbols.ttf".into(),
        "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf".into(),
    ];
    let mut fonts = egui::FontDefinitions::default();
    // The theme's font first (look.rs), so text is drawn in it; egui's own font stays behind it.
    if let Some(bytes) = look::font_files(font).iter().find_map(|f| std::fs::read(f).ok()) {
        fonts.font_data.insert("theme".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        let fam = if look::is_mono(font) { vec![egui::FontFamily::Proportional, egui::FontFamily::Monospace] } else { vec![egui::FontFamily::Proportional] };
        for f in fam { fonts.families.entry(f).or_default().insert(0, "theme".into()); }
    }
    for (i, f) in candidates.iter().enumerate() {
        let Ok(bytes) = std::fs::read(f) else { continue };
        let name = format!("system-{}", i);
        fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] { fonts.families.entry(fam).or_default().push(name.clone()); }
    }
    ctx.set_fonts(fonts);
}


struct App {
    bob: net::Bob,
    chat: Chat,
    rx: Receiver<Value>,
    said: Receiver<String>, // lines from Bob Light
    pal: Pal,       // the theme's colours (look.rs, from /api/look)
    font: String,   // the theme's font, loaded once it changes
    input: String,
    note: String,
    md: CommonMarkCache,
    ask: bool,
    stick: bool,
    cube: Cube,  // the brain cube in its lantern (off unless BOB_QUICK_CUBE=1)
    door: Option<Door>, // the passcode prompt, while the passcode lock is closed
    still: bool, // the theme's "animation off": the lantern hangs still
}

/// The passcode prompt: who can sign in, who is picked and what is typed.
struct Door { people: Vec<lock::Person>, who: usize, code: String, note: String }

impl App {
    fn new(ctx: egui::Context, o: Opts) -> Self {
        let pal = Pal::default();
        pal.apply(&ctx);
        add_system_fonts(&ctx, "system");
        ctx.all_styles_mut(|s| { s.spacing.item_spacing = egui::vec2(8.0, 6.0); });
        let bob = net::Bob::new(o.port);
        let mut chat = Chat::new(&o.session);
        if !o.ask {
            if let Ok(h) = bob.get(&format!("/api/history?session={}", o.session)) { chat.load_history(&h); }
        }
        let (tx, rx) = channel();
        let c2 = ctx.clone();
        let ctx_for_look = ctx.clone();
        // The cube needs Bob's trace events too (and the engine's live picks), on the same one stream.
        let mut cube = Cube::from_env();
        if o.ask { cube.set_on(false); }
        bob.clone().listen_at(cube.events_path(), tx, move || c2.request_repaint());
        // Bob Light asks on our stdin: "show" brings this window forward (the tray's Show Bob, the Ask key again).
        let (stx, srx) = channel();
        let owned = o.owned;
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if stx.send(line.trim().to_string()).is_err() { return; }
                ctx.request_repaint();
            }
            if owned { std::process::exit(0); } // Bob Light has gone (even if it was stopped without a goodbye)
        });
        let mut app = App { bob, chat, rx, said: srx, pal, font: "system".into(), input: String::new(), note: String::new(), md: CommonMarkCache::default(), ask: o.ask, stick: true, cube, door: None, still: false };
        app.load_look(&ctx_for_look);
        app
    }

    // The theme from the brain (/api/look): at start, and again whenever Style changes ('look' event).
    fn load_look(&mut self, ctx: &egui::Context) {
        let Ok(v) = self.bob.get("/api/look") else { return };
        self.pal = Pal::from_look(&v);
        self.pal.apply(ctx);
        self.still = v.get("still").and_then(|s| s.as_bool()).unwrap_or(false);
        let font = v.get("font").and_then(|f| f.as_str()).unwrap_or("system").to_string();
        if font != self.font { add_system_fonts(ctx, &font); self.font = font; }
    }

    // The passcode lock is closed: nothing of the chat is drawn, only the prompt.
    fn show_door(&mut self, ui: &mut egui::Ui) {
        let (pal, bob) = (self.pal, self.bob.clone());
        let d = self.door.get_or_insert_with(|| Door { people: lock::people(&bob), who: 0, code: String::new(), note: String::new() });
        let mut open = false;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::same(12))).show_inside(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.25);
                ui.label(egui::RichText::new("Lightsmith is locked").strong().size(18.0));
                ui.add_space(8.0);
                if d.people.len() > 1 {
                    ui.label(egui::RichText::new("Who is signing in?").color(pal.muted).small());
                    for (i, p) in d.people.iter().enumerate() {
                        if ui.selectable_label(d.who == i, &p.name).clicked() { d.who = i; d.note.clear(); }
                    }
                    ui.add_space(8.0);
                }
                let asks = d.people[d.who].passcode;
                let mut enter = false;
                if asks {
                    let r = ui.add(egui::TextEdit::singleline(&mut d.code).password(true).hint_text("Passcode").desired_width(220.0));
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if d.code.is_empty() { r.request_focus(); }
                }
                ui.add_space(8.0);
                if (ui.add_enabled(!asks || !d.code.is_empty(), egui::Button::new("Unlock")).clicked() || enter) && (!asks || !d.code.is_empty()) {
                    match lock::unlock(&bob, &d.people[d.who].id, &d.code) { Ok(()) => open = true, Err(e) => d.note = e }
                    d.code.clear();
                }
                if !d.note.is_empty() { ui.label(egui::RichText::new(&d.note).color(pal.bad)); }
                ui.add_space(8.0);
                ui.label(egui::RichText::new(lock::FORGOT).color(pal.muted).small());
            });
        });
        if open { self.opened(ui.ctx()); }
    }

    // Unlocked: the chat of whoever is in now, from the start.
    fn opened(&mut self, ctx: &egui::Context) {
        self.door = None;
        self.input.clear();
        self.note.clear();
        let mut chat = Chat::new(&self.chat.session);
        chat.connected = self.chat.connected;
        if !self.ask {
            if let Ok(h) = self.bob.get(&format!("/api/history?session={}", chat.session)) { chat.load_history(&h); }
        }
        self.chat = chat;
        self.stick = true;
        self.load_look(ctx);
        ctx.request_repaint();
    }

    fn send(&mut self) {
        let text = self.input.trim().to_string();
        if text.is_empty() { return; }
        self.input.clear();
        self.chat.said(&text);
        self.stick = true;
        let effort = if self.ask { "low" } else { "medium" };
        match self.bob.post("/api/chat", &json!({ "sessionId": self.chat.session, "text": text, "effort": effort })) {
            Ok(v) => { self.note = match v.get("ahead").and_then(|a| a.as_u64()) { Some(n) if n > 0 => format!("Queued, {} ahead.", n), _ => String::new() }; }
            Err(e) => self.note = e,
        }
    }

    fn answer(&mut self, id: &str, allow: bool, note: Option<&str>) {
        let mut body = json!({ "id": id, "allow": allow });
        if let Some(n) = note { body["note"] = json!(n); }
        if let Err(e) = self.bob.post("/api/approve", &body) { self.note = e; }
    }

    fn full_bob(&mut self) {
        if let Err(e) = self.bob.post("/api/harness/show", &json!({})) { self.note = e; }
    }
}

impl egui_software_backend::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut SoftwareBackend) {
        let ctx = &ui.ctx().clone();
        let mut restyle = false;
        while let Ok(ev) = self.rx.try_recv() {
            if ev.get("type").and_then(|t| t.as_str()) == Some("look") { restyle = true; continue; }
            self.cube.on_event(&ev);
            if self.chat.on_event(&ev) { self.stick = true; }
        }
        if restyle { self.load_look(ctx); }
        let pal = self.pal;
        if self.ask && ctx.input(|i| i.key_pressed(egui::Key::Escape)) { std::process::exit(0); }
        while let Ok(line) = self.said.try_recv() {
            match line.as_str() {
                "show" => { ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false)); ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true)); ctx.send_viewport_cmd(egui::ViewportCommand::Focus); }
                "close" => std::process::exit(0),
                _ => {}
            }
        }

        if lock::locked(&self.bob.base) { return self.show_door(ui); }
        if self.door.is_some() { self.opened(ctx); } // switched off somewhere else
        egui::Panel::top("bar").resizable(false).frame(egui::Frame::new().fill(pal.panel).inner_margin(egui::Margin::symmetric(12, 8))).show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Bob").strong().size(16.0));
                let line = if !self.chat.connected { "Connecting…".to_string() } else if self.chat.busy { "Answering…".to_string() } else { self.chat.status.clone() };
                ui.label(egui::RichText::new(line).color(pal.muted).small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Full Bob").on_hover_text("Open Bob's full window: Settings, the Lab, games and everything else").clicked() { self.full_bob(); }
                });
            });
        });

        if self.cube.is_on() {
            let h = (ui.available_height() * 0.38).clamp(140.0, 280.0);
            egui::Panel::top("cube").resizable(false).exact_size(h).frame(egui::Frame::new().fill(pal.bg)).show_inside(ui, |ui| {
                self.cube.ui(ui, pal.accent, self.still);
            });
        }

        egui::Panel::bottom("type").resizable(false).frame(egui::Frame::new().fill(pal.panel).inner_margin(egui::Margin::same(10))).show_inside(ui, |ui| {
            if !self.note.is_empty() { ui.label(egui::RichText::new(&self.note).color(pal.muted).small()); }
            ui.horizontal(|ui| {
                let busy = self.chat.busy;
                let w = ui.available_width() - if busy { 70.0 } else { 64.0 };
                let edit = egui::TextEdit::multiline(&mut self.input).hint_text("Say something to Bob").desired_rows(if self.ask { 2 } else { 1 }).desired_width(w).return_key(None);
                let r = ui.add(edit);
                let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                if enter { if self.input.ends_with('\n') { self.input.pop(); } self.send(); r.request_focus(); }
                if busy {
                    if ui.button("Stop").clicked() { if let Err(e) = self.bob.post("/api/stop", &json!({})) { self.note = e; } }
                } else if ui.add_enabled(!self.input.trim().is_empty(), egui::Button::new("Send")).clicked() { self.send(); }
                if self.chat.msgs.is_empty() && self.input.is_empty() { r.request_focus(); }
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::symmetric(12, 8))).show_inside(ui, |ui| {
            let stick = std::mem::replace(&mut self.stick, false);
            let mut answers: Vec<(String, bool, Option<String>)> = vec![];
            let mut open_full = false;
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (i, m) in self.chat.msgs.iter().enumerate() {
                    match m.kind {
                        Kind::You => {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                egui::Frame::new().fill(pal.you).corner_radius(pal.radius + 2.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                                    ui.set_max_width(ui.available_width() * 0.8);
                                    ui.add(egui::Label::new(&m.text).wrap().selectable(true));
                                });
                            });
                        }
                        Kind::Bob => {
                            if m.text.trim().is_empty() { if self.chat.busy && i + 1 == self.chat.msgs.len() { ui.label(egui::RichText::new("…").color(pal.muted)); } continue; }
                            egui::Frame::new().fill(pal.card).corner_radius(pal.radius + 2.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                                ui.push_id(i, |ui| { CommonMarkViewer::new().show(ui, &mut self.md, &m.text); });
                            });
                        }
                        Kind::Step => { ui.label(egui::RichText::new(format!("· {}", m.text)).color(pal.muted).small()); }
                        Kind::Note => { ui.label(egui::RichText::new(&m.text).color(pal.muted).italics()); }
                        Kind::Problem => { ui.label(egui::RichText::new(&m.text).color(pal.bad)); }
                        Kind::Card => {
                            let Some(c) = &m.card else { continue };
                            egui::Frame::new().stroke(egui::Stroke::new(1.0_f32, pal.accent)).corner_radius(pal.radius).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(&m.text).strong()).wrap());
                                if let Some(a) = &c.answer { ui.label(egui::RichText::new(a).color(pal.muted)); return; }
                                ui.horizontal_wrapped(|ui| {
                                    if !c.simple {
                                        if ui.button("Answer in full Bob").clicked() { open_full = true; }
                                    } else if c.choices.is_empty() {
                                        if ui.add(egui::Button::new("Allow").fill(pal.accent.gamma_multiply(0.6))).clicked() { answers.push((c.id.clone(), true, None)); }
                                        if ui.button("Don't").clicked() { answers.push((c.id.clone(), false, None)); }
                                    } else {
                                        for ch in &c.choices { if ui.button(ch).clicked() { answers.push((c.id.clone(), true, Some(ch.clone()))); } }
                                    }
                                });
                            });
                        }
                    }
                    ui.add_space(4.0);
                }
                if stick { ui.scroll_to_cursor(Some(egui::Align::BOTTOM)); }
            });
            for (id, allow, note) in answers {
                self.answer(&id, allow, note.as_deref());
                if let Some(c) = self.chat.msgs.iter_mut().filter_map(|m| m.card.as_mut()).find(|c| c.id == id) { c.answer = Some(note.unwrap_or_else(|| if allow { "Allowed".into() } else { "Not allowed".into() })); }
            }
            if open_full { self.full_bob(); }
        });
    }
}

fn main() {
    let o = opts();
    let size = if o.ask { egui::vec2(640.0, 420.0) } else { egui::vec2(520.0, 760.0) };
    let mut cfg = SoftwareBackendAppConfiguration::new()
        .inner_size(Some(size))
        .min_inner_size(Some(egui::vec2(360.0, 300.0)))
        .title(Some(if o.ask { "Ask Bob" } else { "Bob" }.to_string()));
    if o.ask { cfg = cfg.window_level(Some(egui::WindowLevel::AlwaysOnTop)); }
    if let Err(e) = egui_software_backend::run_app_with_software_backend(cfg, move |ctx| App::new(ctx, Opts { port: o.port, ask: o.ask, session: o.session.clone(), owned: o.owned })) {
        eprintln!("Bob's quick view couldn't open a window: {:?}", e);
        std::process::exit(1);
    }
}
