//! Games: Bob's small games (src/games.js in the brain) as a native page. The brain runs every game; this page is a
//! view of GET /api/games and the "games" events (state, token, announce), and sends one move field per call.
//! Drawing lives here; the state, the move fields and the text boards live in games_state.rs, tested without a window.
use crate::spec::PageSpec;
use lightsmith_shell::{Ctx, Page, Reply};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, divider, strong, Kind, Status};
use egui::{Align, CornerRadius, Frame, Key, Layout, Margin, RichText, ScrollArea, Stroke, Ui};
use serde_json::Value;

#[path = "games_state.rs"]
pub mod state;
use state::{Req, State};

pub struct GamesView {
    spec: PageSpec,
    st: State,
}

impl GamesView {
    pub fn new(spec: PageSpec) -> Self { GamesView { spec, st: State::default() } }

    fn send(&self, cx: &Ctx, r: Req) {
        match r {
            Req::Get { tag, path } => cx.spawn(self.spec.id, tag, move |b| b.get(path)),
            Req::Post { tag, path, body } => cx.spawn(self.spec.id, tag, move |b| b.post(path, &body)),
        }
    }

    fn card<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
        let t = widgets::theme(ui);
        Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
            .inner_margin(Margin::same(SPACE[3] as i8)).show(ui, |ui| { ui.set_width(ui.available_width()); body(ui) }).inner
    }

    fn message(&self, ui: &mut Ui) {
        if !self.st.msg.is_empty() {
            let t = widgets::theme(ui);
            ui.add_space(SPACE[1]);
            ui.label(RichText::new(state::plain(&self.st.msg)).size(BODY).color(t.danger));
        }
    }

    // ---------- The lobby ----------
    fn lobby(&mut self, ui: &mut Ui, out: &mut Vec<Req>) {
        let t = widgets::theme(ui);
        let refusal = self.st.refusal();
        if !refusal.is_empty() {
            Self::card(ui, |ui| { ui.horizontal(|ui| { badge(ui, Status::Warn, "Not ready"); ui.label(RichText::new(&refusal).size(BODY).color(t.text)); }); });
            ui.add_space(SPACE[2]);
        }
        ui.label(RichText::new("Pick a game. The app runs the game and checks every move; Bob only talks. Nothing loads until you press Start.").size(BODY).color(t.muted));
        self.message(ui);
        ui.add_space(SPACE[2]);
        let games = state::lobby(&self.st.view);
        let levels = state::levels(&self.st.view);
        let can = refusal.is_empty() && !self.st.busy();
        Self::card(ui, |ui| {
            for (i, g) in games.iter().enumerate() {
                if i > 0 { ui.add_space(SPACE[1]); divider(ui); ui.add_space(SPACE[1]); }
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 120.0).max(160.0));
                        ui.label(strong(&g.name, SUBTITLE).color(t.text));
                        ui.label(RichText::new(&g.about).size(SMALL).color(t.muted));
                        if g.has_level {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Level").size(SMALL).color(t.muted));
                                let cur = self.st.level_of(&g.id);
                                for (id, word) in &levels {
                                    let k = if *id == cur { Kind::Secondary } else { Kind::Ghost };
                                    if button(ui, k, if *id == cur { Some("check") } else { None }, word).clicked() { self.st.level.insert(g.id.clone(), id.clone()); }
                                }
                            });
                        }
                        if g.has_daily {
                            ui.horizontal(|ui| {
                                let done = !g.today.is_empty();
                                if ui.add_enabled_ui(can && !done, |ui| button(ui, Kind::Secondary, Some("timer"), "Today's puzzle")).inner.clicked() {
                                    out.push(self.st.start(&g.id, true));
                                }
                                let mut words = match g.today.as_str() { "won" => "Solved today. A new one comes tomorrow.".to_string(), "" => "The same puzzle for everyone today.".to_string(), _ => "Played today. A new one comes tomorrow.".to_string() };
                                if g.streak > 0 { words.push_str(&format!(" {} day{} in a row", g.streak, if g.streak == 1 { "" } else { "s" })); }
                                if g.best > 0 { words.push_str(&format!(" (best {}).", g.best)); }
                                ui.label(RichText::new(words).size(SMALL).color(t.muted));
                            });
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if ui.add_enabled_ui(can, |ui| button(ui, Kind::Primary, None, "Start")).inner.clicked() { out.push(self.st.start(&g.id, false)); }
                    });
                });
            }
            if games.is_empty() { ui.label(RichText::new("The brain listed no games.").size(BODY).color(t.muted)); }
        });

        let rows = state::scoreboard(&self.st.view);
        if !rows.is_empty() {
            widgets::heading(ui, "Scoreboard");
            Self::card(ui, |ui| {
                egui::Grid::new("games-scores").num_columns(6).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                    for h in ["Game", "Played", "You won", "Bob won", "Shared", "Best run"] { ui.label(RichText::new(h).size(SMALL).color(t.muted)); }
                    ui.end_row();
                    for (name, p, w, l, d, best) in rows {
                        ui.label(RichText::new(name).size(BODY).color(t.text));
                        for x in [p, w, l, d, best] { ui.label(RichText::new(x.to_string()).size(BODY).color(t.text)); }
                        ui.end_row();
                    }
                });
            });
        }
    }

    // ---------- A game ----------
    fn game(&mut self, ui: &mut Ui, out: &mut Vec<Req>) {
        let t = widgets::theme(ui);
        let g = self.st.game().clone();
        let playing = self.st.playing();
        let busy = self.st.busy();
        ui.horizontal(|ui| {
            ui.label(strong(&state::plain(state::s(&g, "name")), TITLE).color(t.text));
            let res = state::result_words(&g);
            if !res.is_empty() { badge(ui, match state::s(&g, "won") { "you" => Status::Ok, "bob" | "none" => Status::Off, _ => Status::Ok }, res); }
            else if busy { badge(ui, Status::Busy, "Bob is thinking"); }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if playing {
                    if ui.add_enabled_ui(!self.st.stopping && !self.st.pending, |ui| button(ui, Kind::Secondary, Some("close"), "Stop")).inner.clicked() { self.st.stopping = true; }
                } else if ui.add_enabled_ui(!self.st.pending, |ui| button(ui, Kind::Secondary, Some("chevronLeft"), "Back to the games")).inner.clicked() {
                    out.push(self.st.close());
                }
            });
        });
        let note = if !state::s(&g, "daily").is_empty() { "Today's puzzle".to_string() }
            else { let l = state::s(&g, "level"); if l.is_empty() || l == "normal" { String::new() } else { state::levels(&self.st.view).into_iter().find(|x| x.0 == l).map(|x| x.1).unwrap_or_default() } };
        if !note.is_empty() { ui.label(RichText::new(note).size(SMALL).color(t.muted)); }

        if self.st.stopping && playing {
            ui.add_space(SPACE[1]);
            Self::card(ui, |ui| {
                ui.label(strong("Stop this game?", BODY).color(t.text));
                ui.label(RichText::new("It counts as unfinished.").size(SMALL).color(t.muted));
                ui.horizontal(|ui| {
                    if button(ui, Kind::Danger, None, "Stop the game").clicked() { out.push(self.st.end()); }
                    if button(ui, Kind::Secondary, None, "Keep playing").clicked() { self.st.stopping = false; }
                });
            });
        }

        ui.add_space(SPACE[2]);
        let bd = state::board(&g);
        if bd.coming { ui.label(RichText::new(state::COMING).size(BODY).color(t.muted)); }
        if !bd.rows.is_empty() || !bd.notes.is_empty() {
            Self::card(ui, |ui| {
                for r in &bd.rows { ui.label(RichText::new(r).monospace().size(SUBTITLE).color(t.text)); }
                if !bd.rows.is_empty() && !bd.notes.is_empty() { ui.add_space(SPACE[1]); }
                for n in &bd.notes { ui.label(RichText::new(n).size(SMALL).color(t.muted)); }
            });
        }

        ui.add_space(SPACE[2]);
        let two = g.get("two").and_then(Value::as_array).cloned().unwrap_or_default();
        let log = state::log_lines(&g);
        Self::card(ui, |ui| {
            ScrollArea::vertical().id_salt("games-log").max_height(260.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                if log.is_empty() && self.st.live.is_empty() { ui.label(RichText::new("The game's moves appear here.").size(SMALL).color(t.muted)); }
                for l in &log {
                    if l.who.is_empty() { ui.label(RichText::new(&l.text).size(SMALL).color(t.muted)); continue; }
                    ui.horizontal_wrapped(|ui| {
                        let who = if l.tag.is_empty() { l.who.clone() } else { format!("{} ({})", l.who, if l.tag == "hint" { "hint" } else { "a guess" }) };
                        ui.label(strong(&who, SMALL).color(if l.who == "Bob" { t.accent } else { t.text }));
                        ui.label(RichText::new(&l.text).size(BODY).color(t.text));
                    });
                }
                if !self.st.live.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(strong("Bob", SMALL).color(t.accent));
                        ui.label(RichText::new(state::plain(&self.st.live)).size(BODY).color(t.text));
                    });
                } else if !self.st.announce.is_empty() {
                    ui.label(RichText::new(&self.st.announce).size(SMALL).color(t.muted));
                }
            });
        });
        if playing && !two.is_empty() {
            let turn = state::n(&g, "twoTurn").max(0) as usize;
            if let Some(name) = two.get(turn).and_then(Value::as_str) {
                ui.label(RichText::new(format!("{}'s turn. Pass the screen when you've moved.", state::plain(name))).size(BODY).color(t.text));
            }
        }

        if let Some(c) = state::controls(&g) {
            ui.add_space(SPACE[2]);
            ui.label(RichText::new(&c.prompt).size(BODY).color(t.text));
            ui.add_enabled_ui(!busy && !self.st.stopping, |ui| {
                if !c.text.is_empty() {
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 120.0 * c.text.len() as f32).max(160.0);
                        let edit = if c.multiline { egui::TextEdit::multiline(&mut self.st.input).desired_rows(2) } else { egui::TextEdit::singleline(&mut self.st.input) };
                        let resp = ui.add(edit.hint_text(c.placeholder).desired_width(w).char_limit(600));
                        let enter = if c.multiline { resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.ctrl) }
                            else { resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) };
                        let mut chosen = enter.then_some(c.text[0].field);
                        for (i, m) in c.text.iter().enumerate() {
                            if button(ui, if i == 0 { Kind::Primary } else { Kind::Secondary }, None, m.label).clicked() { chosen = Some(m.field); }
                        }
                        if let Some(f) = chosen {
                            if let Some(r) = self.st.send_typed(f) { out.push(r); }
                            resp.request_focus();
                        }
                    });
                }
                if !c.buttons.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (label, body) in &c.buttons {
                            if button(ui, Kind::Secondary, None, label).clicked() { out.push(self.st.act(body.clone())); }
                        }
                    });
                }
            });
        }
        self.message(ui);
    }
}

impl Page for GamesView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }

    fn start(&mut self, cx: &mut Ctx) { self.send(cx, self.st.fetch()); }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        if let Some(r) = self.st.on_event(ev) { self.send(cx, r); }
    }

    fn on_reply(&mut self, r: Reply, _cx: &mut Ctx) { self.st.on_reply(&r.tag, r.result); }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let t = widgets::theme(ui);
        let mut out = Vec::new();
        ScrollArea::vertical().id_salt("games-page").auto_shrink([false, false]).show(ui, |ui| {
            if !self.st.game().is_null() { self.game(ui, &mut out); return; }
            ui.label(strong(self.spec.title, TITLE).color(t.text));
            ui.add_space(SPACE[2]);
            if !self.st.loaded {
                if self.st.load_error.is_empty() {
                    ui.horizontal(|ui| { badge(ui, Status::Busy, "Loading"); ui.label(RichText::new("Getting the games from the brain.").size(BODY).color(t.muted)); });
                } else {
                    ui.horizontal(|ui| { badge(ui, Status::Bad, "Not connected"); ui.label(RichText::new(&self.st.load_error).size(BODY).color(t.text)); });
                    if button(ui, Kind::Secondary, None, "Try again").clicked() { self.st.load_error.clear(); out.push(self.st.fetch()); }
                }
                return;
            }
            self.lobby(ui, &mut out);
        });
        for r in out { self.send(cx, r); }
    }
}
