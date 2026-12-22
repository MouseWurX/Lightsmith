//! Lightsmith's Activity page: every task the assistant has, in the order it runs them, what the model is doing now,
//! and downloads. It replaces Bob's Tasks panel, the Now running pane and the Downloads manager with one page.
//!
//! Brain calls (Bob's brain and the Rust brain answer the same):
//! - GET /api/queue; POST /api/queue/{move,retry,pause,resume,cancel,remove,clear}
//! - GET /api/downloads; POST /api/models/{move,pause,resume,cancel,remove,clear}
//! - GET /api/lend/powers (this GPU helping run another Mesh device's model), again on `card-lent` and `lend-powers`
//! - events: `queue` (the whole list), `downloads` (the whole list), `download` (progress), `status` (the model)
pub mod model;

use egui::{RichText, Ui};
use lightsmith_shell::{Ctx, Page, Reply, Slot};
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, divider, heading, strong, Kind, Status};
use model::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const ID: &str = "activity";

pub struct ActivityPage {
    pub tasks: Vec<Task>,
    pub downloads: Vec<Download>,
    pub filter: Filter,
    /// The model's state, from the last `status` event.
    pub now: Option<(Status, String)>,
    /// This computer's GPU helping run another Mesh device's model (GET /api/lend/powers): to, powers.
    pub lent: Value,
    /// The last problem a button ran into.
    pub note: Option<String>,
    pub loaded: bool,
    clock: Box<dyn Fn() -> u64>,
    last_shown: Option<Instant>,
}

impl Default for ActivityPage { fn default() -> Self { Self::new() } }

fn system_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

impl ActivityPage {
    pub fn new() -> Self { Self::with_clock(Box::new(system_ms)) }

    /// A page whose clock is given (tests pass a fixed time).
    pub fn with_clock(clock: Box<dyn Fn() -> u64>) -> Self {
        ActivityPage { tasks: Vec::new(), downloads: Vec::new(), filter: Filter::Open, now: None, lent: Value::Null, note: None, loaded: false, clock, last_shown: None }
    }

    pub fn reload(&self, cx: &Ctx) {
        cx.spawn(ID, "queue", |b| b.get("/api/queue"));
        cx.spawn(ID, "downloads", |b| b.get("/api/downloads"));
        cx.spawn(ID, "lent", |b| b.get("/api/lend/powers"));
    }

    fn send(&mut self, c: Call, cx: &Ctx) {
        self.note = None;
        let Call { route, body } = c;
        cx.spawn(ID, format!("act:{route}"), move |b| b.post(route, &body));
    }

    /// A task's button was pressed.
    pub fn task_act(&mut self, id: &str, act: TaskAct, cx: &mut Ctx) {
        if act == TaskAct::OpenChat { cx.go_to = Some("chat"); return; }
        if let Some(c) = task_call(&self.tasks, id, act) { self.send(c, cx); }
    }

    /// A download's button was pressed.
    pub fn download_act(&mut self, id: &str, act: DlAct, cx: &mut Ctx) {
        if let Some(c) = download_call(&self.downloads, id, act) { self.send(c, cx); }
    }

    pub fn clear_tasks(&mut self, cx: &mut Ctx) { self.send(Call { route: "/api/queue/clear", body: json!({}) }, cx); }
    pub fn clear_downloads(&mut self, cx: &mut Ctx) { self.send(Call { route: "/api/models/clear", body: json!({}) }, cx); }

    /// Tasks waiting on you, for a count beside the page's name.
    pub fn needs_you(&self) -> usize { self.tasks.iter().filter(|t| t.status == "needs you").count() }
}

fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    egui::Frame::new().fill(t.surface).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL))
        .inner_margin(egui::Margin::same(SPACE[2] as i8))
        .show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); });
}

/// A thin progress bar the width of the row.
fn meter(ui: &mut Ui, share: Option<f32>) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, egui::CornerRadius::same(2), t.surface2);
    let w = match share { Some(s) => r.width() * s, None => r.width() };
    let fill = if share.is_some() { t.accent } else { t.accent.gamma_multiply(0.4) };
    p.rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(w, r.height())), egui::CornerRadius::same(2), fill);
}

enum Act { Task(String, TaskAct), Dl(String, DlAct), Filter(Filter), ClearTasks, ClearDownloads, Reload }

/// One row's first line: icon, words and status on the left, the buttons on the right.
fn row_head(ui: &mut Ui, icon_name: &str, words: &str, tip: &str, status: (Status, &str), buttons: impl FnOnce(&mut Ui)) {
    let t = lightsmith_ui::theme_of(ui.ctx());
    egui::Sides::new().shrink_left().truncate().show(ui, |ui| {
        if let Some(img) = icon(ui.ctx(), icon_name, ICON_SMALL, t.muted) { ui.add(img); }
        badge(ui, status.0, status.1);
        ui.add(egui::Label::new(RichText::new(words).size(BODY).color(t.text)).truncate()).on_hover_text(tip);
    }, buttons);
}

/// A muted line under the first, lined up with the words.
fn under(ui: &mut Ui, text: &str, size: f32) {
    if text.is_empty() { return; }
    let t = lightsmith_ui::theme_of(ui.ctx());
    ui.horizontal(|ui| { ui.add_space(ICON_SMALL + SPACE[1]); ui.add(egui::Label::new(RichText::new(text).size(size).color(t.muted)).wrap()); });
}

fn task_row(ui: &mut Ui, task: &Task, now: u64, acts: &mut Vec<Act>) {
    let words = if task.pictures > 0 { format!("{} (+{} picture{})", task.text, task.pictures, if task.pictures > 1 { "s" } else { "" }) } else { task.text.clone() };
    let (s, w) = task.badge();
    row_head(ui, task.icon(), &words, &task.text, (s, &w), |ui| {
        for a in task.actions().into_iter().rev() {
            let kind = if a == TaskAct::OpenChat { Kind::Primary } else { Kind::Ghost };
            if button(ui, kind, None, a.label(task)).on_hover_text(a.tip()).clicked() { acts.push(Act::Task(task.id.clone(), a)); }
        }
    });
    under(ui, &task.detail(now), SMALL);
    for st in &task.steps { under(ui, st, CAPTION); }
}

fn download_row(ui: &mut Ui, d: &Download, now: u64, acts: &mut Vec<Act>) {
    let (s, w) = d.badge(now);
    row_head(ui, if d.kind == "engine" { "server" } else { "download" }, &d.name, &d.name, (s, w), |ui| {
        for a in d.actions(now).into_iter().rev() {
            let kind = if a == DlAct::Resume { Kind::Secondary } else { Kind::Ghost };
            if button(ui, kind, None, a.label(d)).on_hover_text(a.tip(d)).clicked() { acts.push(Act::Dl(d.id.clone(), a)); }
        }
    });
    if d.state == "downloading" || d.state == "paused" {
        ui.horizontal(|ui| { ui.add_space(ICON_SMALL + SPACE[1]); meter(ui, d.share().or(Some(0.0)).filter(|_| d.state != "downloading" || d.total > 0.0)); });
    }
    under(ui, &d.detail(now), SMALL);
}

fn rows<T>(ui: &mut Ui, items: &[T], mut row: impl FnMut(&mut Ui, &T)) {
    for (i, x) in items.iter().enumerate() {
        if i > 0 { ui.add_space(SPACE[1]); divider(ui); ui.add_space(SPACE[1]); }
        row(ui, x);
    }
}

impl Page for ActivityPage {
    fn id(&self) -> &'static str { ID }
    fn title(&self) -> &'static str { "Activity" }
    fn icon(&self) -> &'static str { "hourglass" }
    fn slot(&self) -> Slot { Slot::Main }

    fn start(&mut self, cx: &mut Ctx) { self.reload(cx); }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        match ev.get("type").and_then(|x| x.as_str()).unwrap_or("") {
            "queue" => { self.tasks = read_tasks(ev); self.loaded = true; }
            "downloads" => self.downloads = read_downloads(ev),
            "download" => {
                let id = ev.get("id").map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default();
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) { d.tick(ev); }
            }
            "card-lent" | "lend-powers" => cx.spawn(ID, "lent", |b| b.get("/api/lend/powers")),
            "status" => { if let Some(n) = now_from(ev) { self.now = Some(n); } }
            _ => {}
        }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        match (r.tag.as_str(), r.result) {
            ("queue", Ok(v)) => { self.tasks = read_tasks(&v); self.loaded = true; }
            ("downloads", Ok(v)) => self.downloads = read_downloads(&v),
            ("lent", Ok(v)) => self.lent = v,
            ("queue" | "downloads" | "lent", Err(_)) => {}
            (tag, res) if tag.starts_with("act:") => {
                let failed = match &res {
                    Err(e) => Some(e.clone()),
                    Ok(v) if v.get("ok").and_then(|x| x.as_bool()) == Some(false) => Some("That item has already finished or left the list.".into()),
                    _ => None,
                };
                if let Some(e) = failed { self.note = Some(e); }
                self.reload(cx);
            }
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        // Coming back to the page after a while: read both lists again, in case an event was missed.
        if self.last_shown.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) { self.reload(cx); }
        self.last_shown = Some(Instant::now());
        let t = lightsmith_ui::theme_of(ui.ctx());
        let now = (self.clock)();
        let mut acts: Vec<Act> = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong("Activity", TITLE).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, Kind::Ghost, None, "Refresh").clicked() { acts.push(Act::Reload); }
                    if let Some((s, w)) = &self.now { badge(ui, *s, w); }
                });
            });
            ui.label(RichText::new("Tasks run one at a time, from the top. Downloads run beside them.").size(BODY).color(t.muted));
            let lent = lightsmith_ui::mesh_status::lent_line(&self.lent);
            if !lent.is_empty() { ui.add_space(SPACE[1]); badge(ui, Status::Busy, &lent); }
            if let Some(n) = &self.note { ui.add_space(SPACE[1]); badge(ui, Status::Warn, n); }

            heading(ui, "Tasks");
            ui.horizontal(|ui| {
                for f in Filter::ALL {
                    let word = if f == Filter::All { f.word().to_string() } else { format!("{} ({})", f.word(), count(&self.tasks, f)) };
                    if ui.selectable_label(self.filter == f, RichText::new(word).size(SMALL)).clicked() { acts.push(Act::Filter(f)); }
                }
                if can_clear(&self.tasks) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, Kind::Secondary, None, "Clear completed").on_hover_text("Take completed and stopped tasks off the list.").clicked() { acts.push(Act::ClearTasks); }
                    });
                }
            });
            ui.add_space(SPACE[1]);
            card(ui, |ui| {
                let list = shown(&self.tasks, self.filter);
                if !self.loaded { ui.label(RichText::new("Reading the task list.").size(BODY).color(t.muted)); }
                else if list.is_empty() { ui.label(RichText::new(self.filter.empty(self.tasks.len())).size(BODY).color(t.muted)); }
                else { rows(ui, &list, |ui, task| task_row(ui, task, now, &mut acts)); }
            });

            heading(ui, "Downloads");
            let (open, done): (Vec<&Download>, Vec<&Download>) = self.downloads.iter().partition(|d| !d.finished());
            card(ui, |ui| {
                if open.is_empty() { ui.label(RichText::new("Nothing downloading. Models you download from the catalog wait here, and the top one downloads first.").size(BODY).color(t.muted)); }
                else { rows(ui, &open, |ui, d| download_row(ui, d, now, &mut acts)); }
            });
            if !done.is_empty() {
                ui.add_space(SPACE[2]);
                ui.horizontal(|ui| {
                    ui.label(strong("Finished", SUBTITLE).color(t.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, Kind::Secondary, None, "Clear finished").clicked() { acts.push(Act::ClearDownloads); }
                    });
                });
                ui.add_space(SPACE[1]);
                let newest: Vec<&Download> = done.into_iter().rev().collect();
                card(ui, |ui| rows(ui, &newest, |ui, d| download_row(ui, d, now, &mut acts)));
            }
            ui.add_space(SPACE[4]);
        });
        let live = self.downloads.iter().any(|d| d.state == "downloading") || self.tasks.iter().any(|t| t.state == "working");
        if live { ui.ctx().request_repaint_after(Duration::from_secs(1)); }
        for a in acts {
            match a {
                Act::Task(id, a) => self.task_act(&id, a, cx),
                Act::Dl(id, a) => self.download_act(&id, a, cx),
                Act::Filter(f) => self.filter = f,
                Act::ClearTasks => self.clear_tasks(cx),
                Act::ClearDownloads => self.clear_downloads(cx),
                Act::Reload => self.reload(cx),
            }
        }
    }
}
