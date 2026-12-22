//! Lightsmith's Lab page: Bob's Computer Science Lab (public/lab.html and its scripts, the brain's /api/lab calls) as
//! one page in the main window, with Forge and every other Lab tool as a sub-item in the page's own list.
//!
//! Each tool is a module in `tools/` implementing [`kit::Tool`]. The page owns the sub-item list, the brain's
//! `/api/lab` view (shared with every tool), the calls in flight, and routes each reply to the tool that made it.
use egui::{RichText, ScrollArea, Sense};
use lightsmith_shell::{Ctx, Page, Reply, Slot};
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, Kind, Status};
use serde_json::Value;
use std::collections::HashSet;

pub mod kit;
pub mod tools;

use kit::{Group, Net, Tool, SEP};

/// The page's id in the window (replies come back addressed to it).
pub const PAGE_ID: &str = "lab";

pub struct LabPage {
    tools: Vec<Box<dyn Tool>>,
    front: usize,
    loaded: HashSet<&'static str>,
    pending: HashSet<String>,
    /// The brain's `/api/lab` view.
    lab: Value,
    lab_error: String,
    lab_loading: bool,
    pending_reload: bool,
    pending_hand: Option<(&'static str, Value)>,
    /// The window drew the tool list in its rail this frame (`side_menu`), so `show` leaves it out.
    in_rail: bool,
}

impl Default for LabPage { fn default() -> Self { Self::new() } }

impl LabPage {
    pub fn new() -> Self { Self::with_tools(tools::all()) }

    pub fn with_tools(tools: Vec<Box<dyn Tool>>) -> Self {
        LabPage { tools, front: 0, loaded: HashSet::new(), pending: HashSet::new(), lab: Value::Null, lab_error: String::new(), lab_loading: false, pending_reload: false, pending_hand: None, in_rail: false }
    }

    /// The tools in list order (for tests and the window's search).
    pub fn tools(&self) -> impl Iterator<Item = (&'static str, &'static str, Group)> + '_ { self.tools.iter().map(|t| (t.id(), t.title(), t.group())) }
    pub fn front(&self) -> &'static str { self.tools[self.front].id() }
    pub fn lab(&self) -> &Value { &self.lab }
    /// Calls still waiting for the brain.
    pub fn in_flight(&self) -> usize { self.pending.len() + self.lab_loading as usize }

    /// Brings a tool to the front by id; loads it the first time.
    pub fn open(&mut self, id: &str, cx: &mut Ctx) {
        if let Some(i) = self.tools.iter().position(|t| t.id() == id) { self.front = i; self.ensure_loaded(cx); }
    }

    /// Runs `f` on one tool with a `Net`, as a button press in it would (tests and the window's shortcuts).
    pub fn with_tool(&mut self, id: &str, cx: &mut Ctx, f: impl FnOnce(&mut dyn Tool, &mut Net)) {
        let Some(i) = self.tools.iter().position(|t| t.id() == id) else { return };
        let tid = self.tools[i].id();
        let mut net = Net::new(cx, tid, &mut self.pending);
        f(self.tools[i].as_mut(), &mut net);
        let (reload, open, hand) = (net.reload_lab, net.open, net.handoff.take());
        self.after(reload, open, hand, cx);
    }

    fn read_lab(&mut self, cx: &mut Ctx) {
        if self.lab_loading { return; }
        self.lab_loading = true;
        cx.spawn(PAGE_ID, "", |b| b.get("/api/lab"));
    }

    fn ensure_loaded(&mut self, cx: &mut Ctx) {
        let tool = &mut self.tools[self.front];
        if self.loaded.insert(tool.id()) {
            let id = tool.id();
            let mut net = Net::new(cx, id, &mut self.pending);
            tool.load(&mut net);
            let (reload, open, hand) = (net.reload_lab, net.open, net.handoff.take());
            self.after(reload, open, hand, cx);
        }
    }

    fn after(&mut self, reload: bool, open: Option<&'static str>, hand: Option<(&'static str, Value)>, cx: &mut Ctx) {
        if reload { self.read_lab(cx); }
        if let Some((to, data)) = hand {
            if let Some(i) = self.tools.iter().position(|t| t.id() == to) {
                self.front = i;
                self.ensure_loaded(cx);
                let lab = self.lab.clone();
                let tool = &mut self.tools[i];
                let mut net = Net::new(cx, to, &mut self.pending);
                tool.receive(data, &mut net, &lab);
                let (r, o) = (net.reload_lab, net.open);
                if r { self.read_lab(cx); }
                if let Some(id) = o { self.open(id, cx); }
            }
            return;
        }
        if let Some(id) = open { self.open(id, cx); }
    }

    fn list(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let t = widgets::theme(ui);
        let mut pick = None;
        for g in Group::ALL {
            let members: Vec<usize> = (0..self.tools.len()).filter(|&i| self.tools[i].group() == g).collect();
            if members.is_empty() { continue; }
            ui.add_space(SPACE[1]);
            ui.label(widgets::strong(g.title(), CAPTION).color(t.muted));
            for i in members {
                let front = i == self.front;
                let (fill, tint) = if front { (t.surface2, t.text) } else { (egui::Color32::TRANSPARENT, t.muted) };
                let r = egui::Frame::new().fill(fill).corner_radius(egui::CornerRadius::same(RADIUS_CONTROL))
                    .inner_margin(egui::Margin::symmetric(SPACE[1] as i8, 3)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if let Some(img) = icon(ui.ctx(), self.tools[i].icon(), ICON_SMALL, tint) { ui.add(img); }
                            ui.label(RichText::new(self.tools[i].title()).size(SMALL).color(tint));
                        });
                    }).response.interact(Sense::click());
                if r.clicked() { pick = Some(i); }
            }
        }
        pick
    }
}

impl Page for LabPage {
    fn id(&self) -> &'static str { PAGE_ID }
    fn title(&self) -> &'static str { "Lab" }
    fn icon(&self) -> &'static str { "flask" }
    fn slot(&self) -> Slot { Slot::Main }

    fn start(&mut self, cx: &mut Ctx) { self.read_lab(cx); }

    fn has_side_menu(&self) -> bool { true }

    /// The tool list, in the window's rail in place of the main pages, so the tools get the full page width.
    fn side_menu(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        self.in_rail = true;
        let mut pick = None;
        ScrollArea::vertical().id_salt("lab-list-rail").auto_shrink([false, false]).show(ui, |ui| { ui.spacing_mut().item_spacing.y = 2.0; pick = self.list(ui); });
        if let Some(i) = pick { self.front = i; self.ensure_loaded(cx); }
    }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        // Lab jobs report through the brain's event stream; any lab event may change the runs list.
        let kind = ev.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "quick-connected" || kind.starts_with("lab") { self.read_lab(cx); }
        let mut reload = false; let mut open = None; let mut hand = None;
        for tool in self.tools.iter_mut() {
            let mut net = Net::new(cx, tool.id(), &mut self.pending);
            tool.event(ev, &mut net);
            reload |= net.reload_lab; open = open.or(net.open); hand = hand.or(net.handoff.take());
        }
        self.after(reload, open, hand, cx);
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        if r.tag.is_empty() {
            self.lab_loading = false;
            match r.result { Ok(v) => { self.lab = v; self.lab_error.clear(); } Err(e) => self.lab_error = e }
            return;
        }
        self.pending.remove(&r.tag);
        let Some((tool_id, tag)) = r.tag.split_once(SEP) else { return };
        let Some(tool) = self.tools.iter_mut().find(|t| t.id() == tool_id) else { return };
        let id = tool.id();
        let mut net = Net::new(cx, id, &mut self.pending);
        tool.reply(tag, r.result, &mut net);
        let (reload, open, hand) = (net.reload_lab, net.open, net.handoff.take());
        self.after(reload, open, hand, cx);
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        self.ensure_loaded(cx);
        let t = widgets::theme(ui);
        let mut pick = None;
        // The tool list sits in the window's rail (side_menu) when the window has room for it there; otherwise here.
        let inline = !std::mem::take(&mut self.in_rail);
        ui.horizontal_top(|ui| {
            if inline {
                ui.allocate_ui_with_layout(egui::vec2(188.0, ui.available_height()), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(188.0);
                    ScrollArea::vertical().id_salt("lab-list").show(ui, |ui| { ui.spacing_mut().item_spacing.y = 2.0; pick = self.list(ui); });
                });
                ui.add_space(SPACE[3]);
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(self.tools[self.front].title(), TITLE).color(t.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, Kind::Ghost, None, "Refresh").clicked() {
                            let id = self.tools[self.front].id();
                            self.loaded.remove(id);
                            self.read_lab(cx);
                        }
                        if self.lab_loading || !self.pending.is_empty() { badge(ui, Status::Busy, "Working"); }
                    });
                });
                if !self.lab_error.is_empty() { kit::error(ui, &self.lab_error); }
                if self.lab.get("on").and_then(Value::as_bool) == Some(false) {
                    kit::card(ui, |ui| {
                        ui.label("The Lab is turned off in the brain's settings. Tools can read but not start jobs.");
                        if button(ui, Kind::Secondary, None, "Open Settings").clicked() { cx.go_to = Some("settings"); }
                    });
                }
                ui.add_space(SPACE[1]);
                ScrollArea::vertical().id_salt(("lab-tool", self.front)).auto_shrink([false, false]).show(ui, |ui| {
                    let tool = &mut self.tools[self.front];
                    let id = tool.id();
                    let mut net = Net::new(cx, id, &mut self.pending);
                    tool.show(ui, &mut net, &self.lab);
                    let (reload, open) = (net.reload_lab, net.open);
                    self.pending_hand = net.handoff.take();
                    if reload || open.is_some() { pick = pick.or(open.and_then(|o| self.tools.iter().position(|t| t.id() == o))); }
                    self.pending_reload = reload;
                });
            });
        });
        if std::mem::take(&mut self.pending_reload) { self.read_lab(cx); }
        if let Some(h) = self.pending_hand.take() { self.after(false, None, Some(h), cx); return; }
        if let Some(i) = pick { self.front = i; self.ensure_loaded(cx); }
    }
}
