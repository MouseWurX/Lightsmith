//! Automations: ready-made routines a plugin brings (Email, Calendar, Office, Files, Web). Each card shows what the
//! routine does and what it needs, takes the few blanks only the person can fill (a time, a folder, a sender), and
//! adds the routine to Routines switched off. The person looks it over and approves it there; nothing runs before.
//! Reading, checking and replies live in state.rs, tested without a window.
use crate::spec::PageSpec;
use egui::{Align, Layout, RichText, ScrollArea, Ui};
use lightsmith_shell::{Ctx, Page, Reply};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, divider, strong, Kind, Status};
use serde_json::Value;

pub mod state;
use state::{Req, State};

use super::adventure::kit;

pub struct AutomationsView {
    spec: PageSpec,
    st: State,
}

impl AutomationsView {
    pub fn new(spec: PageSpec) -> Self {
        let st = State::load(&spec.data, &spec.dir);
        AutomationsView { spec, st }
    }

    pub fn state(&self) -> &State { &self.st }
    /// For tests and screenshots: the state behind the page.
    pub fn state_mut(&mut self) -> &mut State { &mut self.st }

    fn send(&self, cx: &Ctx, r: Req) {
        match r {
            Req::Get { tag, path } => cx.spawn(self.spec.id, tag, move |b| b.get(path)),
            Req::Post { tag, path, body } => cx.spawn(self.spec.id, tag, move |b| b.post(path, &body)),
        }
    }

    fn card(&mut self, ui: &mut Ui, i: usize, out: &mut Vec<Req>) {
        let t = widgets::theme(ui);
        let added = self.st.added(i);
        let busy = self.st.busy == Some(i);
        let open = self.st.open == Some(i);
        let can = self.st.loaded && self.st.busy.is_none();
        let it = self.st.items[i].clone();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 180.0).max(200.0));
                ui.horizontal(|ui| {
                    ui.label(strong(&it.name, SUBTITLE).color(t.text));
                    if added { badge(ui, Status::Ok, "Added"); } else if busy { badge(ui, Status::Busy, "Adding"); }
                });
                if !it.what.is_empty() { ui.label(RichText::new(&it.what).size(BODY).color(t.text)); }
                for n in &it.needs {
                    if let Some(w) = state::need_words(n) { ui.label(RichText::new(w).size(SMALL).color(t.muted)); }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let label = if added { "Add again" } else { "Add to Routines" };
                if it.asks.is_empty() || open {
                    if ui.add_enabled_ui(can, |ui| button(ui, if added { Kind::Secondary } else { Kind::Primary }, None, label)).inner.clicked() {
                        match self.st.add(i) {
                            Ok(r) => out.push(r),
                            Err(e) => self.st.note = Some((false, e)),
                        }
                    }
                } else if ui.add_enabled_ui(can, |ui| button(ui, if added { Kind::Secondary } else { Kind::Primary }, None, if added { "Add again" } else { "Set up" })).inner.clicked() {
                    self.st.open = Some(i);
                    self.st.note = None;
                }
            });
        });
        if open && !it.asks.is_empty() {
            ui.add_space(SPACE[1]);
            egui::Grid::new(("automation-asks", i)).num_columns(2).spacing([SPACE[2], SPACE[1]]).show(ui, |ui| {
                for a in self.st.items[i].asks.iter_mut() {
                    let words = if a.optional { format!("{} (optional)", a.label) } else { a.label.clone() };
                    ui.label(RichText::new(words).size(BODY).color(t.text));
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().min(420.0));
                        kit::field(ui, &mut a.value, &a.hint, 1, 400);
                        if let Err(e) = state::check_value(a) {
                            if !a.value.trim().is_empty() { ui.label(RichText::new(kit::cap(e)).size(SMALL).color(t.danger)); }
                        }
                    });
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                if button(ui, Kind::Ghost, None, "Cancel").clicked() { self.st.open = None; }
            });
        }
    }
}

impl Page for AutomationsView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }

    fn start(&mut self, cx: &mut Ctx) { self.send(cx, self.st.fetch()); }

    fn on_event(&mut self, _ev: &Value, _cx: &mut Ctx) {}

    fn on_reply(&mut self, r: Reply, _cx: &mut Ctx) { self.st.on_reply(&r.tag, r.result); }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let t = widgets::theme(ui);
        let mut out = Vec::new();
        ScrollArea::vertical().id_salt(("automations-page", self.spec.id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.label(strong(self.spec.title, TITLE).color(t.text));
            ui.add_space(SPACE[1]);
            if !self.st.intro.is_empty() { ui.label(RichText::new(&self.st.intro).size(BODY).color(t.muted)); }
            ui.label(RichText::new("Each one is added to Routines switched off. Look it over there and approve it to switch it on.").size(BODY).color(t.muted));
            ui.add_space(SPACE[2]);
            if !self.st.loaded {
                ui.horizontal(|ui| {
                    if self.st.load_error.is_empty() {
                        badge(ui, Status::Busy, "Loading");
                        ui.label(RichText::new("Asking the brain which routines you have.").size(BODY).color(t.muted));
                    } else {
                        badge(ui, Status::Bad, "Not connected");
                        ui.label(RichText::new(&self.st.load_error).size(BODY).color(t.text));
                        if button(ui, Kind::Secondary, None, "Try again").clicked() { self.st.load_error.clear(); out.push(self.st.fetch()); }
                    }
                });
                ui.add_space(SPACE[2]);
            } else if self.st.routines_on == Some(false) {
                kit::panel(ui, "", |ui| {
                    ui.horizontal(|ui| {
                        badge(ui, Status::Warn, "Routines off");
                        ui.label(RichText::new("You can add these now. They run only once Routines is on in Settings, Tools and permissions.").size(BODY).color(t.text));
                    });
                });
            }
            if let Some((good, words)) = self.st.note.clone() {
                ui.horizontal_wrapped(|ui| {
                    badge(ui, if good { Status::Ok } else { Status::Bad }, if good { "Done" } else { "Not added" });
                    ui.label(RichText::new(words).size(BODY).color(t.text));
                    if good && button(ui, Kind::Secondary, Some("routines"), "Open Routines").clicked() { cx.go_to = Some("routines"); }
                });
                ui.add_space(SPACE[2]);
            }
            let n = self.st.items.len();
            kit::panel(ui, "", |ui| {
                for i in 0..n {
                    if i > 0 { ui.add_space(SPACE[1]); divider(ui); ui.add_space(SPACE[1]); }
                    self.card(ui, i, &mut out);
                }
                if n == 0 { ui.label(RichText::new("This plugin lists no routines.").size(BODY).color(t.muted)); }
            });
            for p in &self.st.problems { kit::alert(ui, p); }
        });
        for r in out { self.send(cx, r); }
    }
}
