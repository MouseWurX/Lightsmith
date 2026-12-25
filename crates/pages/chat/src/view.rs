// Draws the chat page from its state (lib.rs, model.rs). Built only from the ui crate's tokens and components: no
// colour or size of its own, line icons only, no emoji.
use crate::model::{self, CardKind, CardState, Effort, Item, MenuAct, MsgMeta, RowKind, Think};
use crate::{extras, remove, ChatPage};
use bob_talk::chat::Kind;
use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use lightsmith_shell::Ctx;
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, button, divider, strong, theme, Kind as Btn, Status};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Things pressed this frame, done once drawing is over.
enum Act { Remove(remove::Act), Incognito, SumUp, Rent, OpenFile(String), HideSecret(usize), Answers(String), WalkDone(String), WalkBack(String), WalkRun(String), UndoReceipt(String), StopAfter, Size(Option<u64>), Dictate, ReadToggle, StopReading, Open(String), New, Send, Stop, Answer(String, String), Attach, Drop(usize), Toggle(String), Menu(usize, MenuAct), EditSave(usize), EditCancel, DeleteYes(usize), DeleteNo }

/// How wide the chat list is when it is out.
const LIST_WIDTH: f32 = 340.0;
/// How much of it shows at the main menu's edge while it is tucked away.
const LIST_EDGE: f32 = 36.0;
/// The height of the header's row and the chat list's.
const HEAD_ROW: f32 = 32.0;
/// Seconds the pointer rests on the edge before the list comes out (so crossing it does nothing), and seconds it is
/// away before the list goes back.
const LIST_REST: f64 = 0.12;
const LIST_LEAVE: f64 = 0.35;
/// Seconds the list takes to slide.
const LIST_SLIDE: f32 = 0.12;

pub fn show(p: &mut ChatPage, ui: &mut Ui, cx: &mut Ctx) {
    let t = theme(ui);
    let mut acts: Vec<Act> = vec![];

    // Files dropped on the window join the next message.
    let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
    if !dropped.is_empty() { p.attach_paths(dropped, cx); }

    let page = ui.max_rect();
    // Room for the edge of the chat list, which starts at the main menu.
    egui::Panel::left("chat-list-edge").resizable(false).exact_size(LIST_EDGE + SPACE[3] - SPACE[4]).show_separator_line(false).frame(Frame::new()).show_inside(ui, |_| {});

    egui::Panel::bottom("composer").resizable(false)
        .frame(Frame::new().inner_margin(Margin { left: 0, right: 0, top: SPACE[2] as i8, bottom: 0 }))
        .show_inside(ui, |ui| composer(p, ui, &mut acts));

    egui::CentralPanel::default().frame(Frame::new().fill(t.background)).show_inside(ui, |ui| {
        header(p, ui, &mut acts);
        for (sid, _, text) in p.conv.elsewhere.clone() {
            Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
                .inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if let Some(img) = icon(ui.ctx(), "bell", ICON_SMALL, t.accent) { ui.add(img); }
                        ui.add(egui::Label::new(RichText::new(format!("A job in another chat needs your approval: {}", text)).size(SMALL)).truncate());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, Btn::Secondary, None, "Open that chat").clicked() { acts.push(Act::Open(sid.clone())); }
                        });
                    });
                });
            ui.add_space(SPACE[1]);
        }
        messages(p, ui, &mut acts);
    });
    chat_list_drawer(p, ui, page, &mut acts);

    // A reply being written: the panel's clock and work line move on.
    if p.conv.busy() { ui.ctx().request_repaint_after(Duration::from_millis(500)); }

    p.pump_voice(cx);
    if p.dictating || p.reading() { ui.ctx().request_repaint_after(Duration::from_millis(100)); }
    for a in acts {
        match a {
            Act::OpenFile(f) => { if let Err(e) = open::that_detached(&f) { p.note = Some((format!("Couldn't open {}: {}", f, e), true)); } }
            Act::UndoReceipt(id) => p.undo_receipt(&id, cx),
            Act::StopAfter => p.stop_after(cx),
            Act::Rent => p.toggle_rent(cx),
            Act::Size(n) => p.set_size(n, cx),
            Act::Dictate => p.dictate(cx),
            Act::ReadToggle => { p.read_replies = !p.read_replies; if !p.read_replies { p.stop_reading(); } }
            Act::StopReading => p.stop_reading(),
            Act::Open(id) => { p.close_list(); p.open_chat(&id, cx); }
            Act::New => { p.close_list(); p.new_chat(cx); }
            Act::Incognito => { p.close_list(); p.new_incognito(cx); }
            Act::Remove(a) => p.remove_act(a, cx),
            Act::SumUp => p.sum_up(cx),
            Act::Send => p.send(cx),
            Act::Stop => p.stop(cx),
            Act::Answer(id, how) => p.answer(&id, &how, cx),
            Act::Answers(hat) => p.set_answers(&hat, cx),
            Act::WalkDone(id) => p.walk_done(&id, cx),
            Act::WalkBack(id) => { if let Some(c) = p.conv.cards.get_mut(&id) { c.walk_back(); } }
            Act::WalkRun(id) => p.walk_run(&id, cx),
            Act::Attach => {
                if let Some(files) = lightsmith_ui::dialog::file().set_title("Attach images").add_filter("Images", &["png", "jpg", "jpeg", "webp"]).pick_files() {
                    p.attach_paths(files, cx);
                }
            }
            Act::Drop(i) => { if i < p.attach.len() { p.attach.remove(i); } }
            Act::Toggle(turn) => { if let Some(th) = p.conv.thinks.get_mut(&turn) { th.open = !th.open; } }
            Act::Menu(i, m) => menu_act(p, i, m, ui.ctx(), cx),
            Act::EditSave(i) => {
                let Some((_, text)) = p.editing.clone() else { continue };
                if text.trim().is_empty() { p.note = Some(("A message can't be empty.".into(), true)); continue; }
                let yours = p.conv.chat.msgs.get(i).map(|m| m.kind == Kind::You).unwrap_or(false);
                if yours { let e = p.effort_now(); p.redo(Some((i, text)), e, cx); } else { p.edit_reply(i, text, cx); }
            }
            Act::HideSecret(i) => if i < p.conv.secrets.len() { p.conv.secrets.remove(i); },
            Act::EditCancel => p.editing = None,
            Act::DeleteYes(i) => p.delete(i, cx),
            Act::DeleteNo => p.confirm_delete = None,
        }
    }
}

fn menu_act(p: &mut ChatPage, i: usize, m: MenuAct, ctx: &egui::Context, cx: &mut Ctx) {
    let text = p.conv.chat.msgs.get(i).map(|m| m.text.clone()).unwrap_or_default();
    match m {
        MenuAct::Copy => { ctx.copy_text(text); p.note = Some(("Copied.".into(), false)); }
        MenuAct::ReadAloud => p.read_aloud(&text, cx),
        MenuAct::TryAgain => { let e = p.effort_now(); p.redo(None, e, cx); }
        MenuAct::TryHarder => p.redo(None, Effort::High, cx),
        MenuAct::Edit => { p.confirm_delete = None; p.editing = Some((i, text)); }
        MenuAct::Delete => { p.editing = None; p.confirm_delete = Some(i); }
        MenuAct::SaveTest => p.save_test(i, cx),
        MenuAct::SaveLesson => p.save_lesson(i, cx),
        MenuAct::UndoChanges => p.undo_changes(i, cx),
    }
}

/// The chat list, tucked behind the main menu with its edge showing. The pointer on the edge brings it out over the
/// conversation, which keeps its place and width; it goes back once the pointer leaves.
fn chat_list_drawer(p: &mut ChatPage, ui: &mut Ui, page: egui::Rect, acts: &mut Vec<Act>) {
    let t = theme(ui);
    let pad = SPACE[4];
    let id = egui::Id::new("chat-list");
    list_pointer(p, ui, page, id);
    let out = ui.ctx().animate_bool_with_time(id.with("out"), p.list_open, LIST_SLIDE);
    let whole = ui.ctx().content_rect();
    let shown = egui::Rect::from_min_size(page.min - Vec2::splat(pad), Vec2::new(egui::lerp(LIST_EDGE..=LIST_WIDTH, out), page.height() + 2.0 * pad)).intersect(whole);
    let working = p.working.iter().any(|s| s.as_str() != p.conv.session());
    // Middle: over the page, under menus, tips and the app's own cards.
    egui::Area::new(id).order(egui::Order::Middle).fixed_pos(shown.min).show(ui.ctx(), |ui| {
        // The whole of it takes the pointer, so nothing under it is pressed or scrolled.
        let r = ui.allocate_rect(shown, Sense::click_and_drag());
        ui.painter().rect_filled(shown, CornerRadius::ZERO, if p.list_open || out > 0.0 { t.surface } else { t.surface2 });
        ui.painter().vline(shown.right() - 0.5, shown.y_range(), Stroke::new(1.0_f32, t.border));
        if out > 0.0 {
            // The list keeps its full width and slides out from the menu's edge.
            let full = egui::Rect::from_min_size(egui::pos2(shown.right() - LIST_WIDTH, shown.top()), Vec2::new(LIST_WIDTH, shown.height()));
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(full.shrink(pad)));
            inner.set_clip_rect(shown);
            chat_list(p, &mut inner, acts);
        } else {
            let at = egui::pos2(shown.center().x, page.top() + HEAD_ROW / 2.0);
            if let Some(img) = icon(ui.ctx(), "list", ICON, t.text) { img.paint_at(ui, egui::Rect::from_center_size(at, Vec2::splat(ICON))); }
            if working { ui.painter().circle_filled(at + Vec2::new(0.0, ICON + SPACE[0]), 3.5, t.accent); }
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Chats"));
        }
        if !p.list_open && r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { p.list_open = true; }
    });
}

/// Brings the list out and puts it away as the pointer comes and goes.
fn list_pointer(p: &mut ChatPage, ui: &mut Ui, page: egui::Rect, id: egui::Id) {
    let ctx = ui.ctx().clone();
    let width = if p.list_open { LIST_WIDTH } else { LIST_EDGE };
    let rect = egui::Rect::from_min_size(page.min - Vec2::splat(SPACE[4]), Vec2::new(width, page.height() + 2.0 * SPACE[4]));
    let (at, now, down, pressed) = ctx.input(|i| (i.pointer.latest_pos(), i.time, i.pointer.any_down(), i.pointer.any_pressed()));
    // Under a menu or a question of the app's, the pointer isn't on the list.
    let over = at.is_some_and(|at| rect.contains(at) && ctx.layer_id_at(at).is_none_or(|l| l.id == id || l.order == egui::Order::Background));
    if p.list_open {
        let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if esc || (pressed && !over) { p.close_list(); return; }
        // Part-way through a search, a selection or a delete it stays, until a click outside or Esc.
        let busy = down || p.remove.picking || p.remove.asking.is_some() || !p.search.trim().is_empty();
        if over || busy { p.list_since = None; return; }
    } else {
        // After it goes back, the pointer has to leave the edge before it brings the list out again.
        if !over { p.list_ready = true; }
        if !over || !p.list_ready || down { p.list_since = None; return; }
    }
    let wait = if p.list_open { LIST_LEAVE } else { LIST_REST };
    let left = wait - (now - *p.list_since.get_or_insert(now));
    if left > 0.0 { ctx.request_repaint_after(Duration::from_secs_f64(left)); return; }
    if p.list_open { p.close_list(); } else { p.list_open = true; p.list_since = None; }
}

fn chat_list(p: &mut ChatPage, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = theme(ui);
    ui.spacing_mut().item_spacing = Vec2::splat(SPACE[1]);
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), HEAD_ROW), Layout::left_to_right(Align::Center), |ui| {
        ui.label(strong("Chats", SUBTITLE).color(t.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, Btn::Secondary, Some("pen"), "New chat").on_hover_text("Start a new chat").clicked() { acts.push(Act::New); }
            if p.extras.incognito_on && button(ui, Btn::Ghost, None, "Incognito").on_hover_text("Start a chat that is never saved and doesn't use memory").clicked() { acts.push(Act::Incognito); }
        });
    });
    ui.add_space(SPACE[0]);
    if let Some(a) = remove::search_row(p, ui) { acts.push(Act::Remove(a)); }
    ui.add_space(SPACE[1]);
    // What a delete did: the same line above the composer is under the list.
    if let Some((text, bad)) = &p.note { ui.label(RichText::new(text).size(SMALL).color(if *bad { t.danger } else { t.muted })); ui.add_space(SPACE[1]); }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let current = p.conv.session().to_string();
    ScrollArea::vertical().id_salt("chat-list-scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // The company heads first, each with its own chat.
        let q = p.search.trim().to_lowercase();
        let heads: Vec<&model::HeadInfo> = p.heads.iter().filter(|h| h.name.to_lowercase().contains(&q)).collect();
        for h in &heads {
            if row(ui, &h.name, &h.detail, h.session == current, false, p.working.contains(&h.session)).on_hover_text(&h.tip).clicked() { acts.push(Act::Open(h.session.clone())); }
        }
        if !heads.is_empty() { ui.add_space(SPACE[0]); divider(ui); ui.add_space(SPACE[0]); }
        let mut list = model::filter_chats(&p.chats, &p.search);
        list.retain(|c| !p.heads.iter().any(|h| h.session == c.id));
        // A new chat isn't saved until its first message: it shows at the top meanwhile.
        if !p.chats.iter().any(|c| c.id == current) && p.head().is_none() && p.search.trim().is_empty() {
            if p.incognito() { row(ui, extras::INCOGNITO, extras::INCOGNITO_DETAIL, true, false, false); }
            else { row(ui, "New chat", if p.conv.chat.msgs.is_empty() { "Not saved yet" } else { "Saving" }, true, false, false); }
        }
        if list.is_empty() && heads.is_empty() && !p.search.trim().is_empty() { ui.label(RichText::new("No chats match.").size(SMALL).color(t.muted)); }
        for c in list {
            if p.remove.asking.as_deref() == Some(c.id.as_str()) { if let Some(a) = remove::ask(ui, c) { acts.push(Act::Remove(a)); } continue; }
            let working = p.working.contains(&c.id);
            let picking = p.remove.picking;
            let on = if picking { p.remove.picked.contains(&c.id) } else { c.id == current };
            let r = row(ui, &c.title, &model::ago(now, c.touched), on, c.pinned, working);
            // A chat that is working stays: nothing to press on it but opening it.
            if let Some(a) = (!working).then(|| remove::on_row(ui, &r, c, picking, on)).flatten() { acts.push(Act::Remove(a)); }
            else if r.clicked() && !picking { acts.push(Act::Open(c.id.clone())); }
        }
    });
}

fn row(ui: &mut Ui, title: &str, detail: &str, on: bool, pinned: bool, working: bool) -> egui::Response {
    let t = theme(ui);
    let fill = if on { t.surface2 } else { egui::Color32::TRANSPARENT };
    let r = Frame::new().fill(fill).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(title).size(BODY).color(t.text)).truncate().selectable(false));
            ui.horizontal(|ui| {
                if pinned { ui.label(RichText::new("Pinned").size(CAPTION).color(t.accent)); }
                if working { badge(ui, Status::Busy, "Working"); } else { ui.add(egui::Label::new(RichText::new(detail).size(CAPTION).color(t.muted)).truncate().selectable(false)); }
            });
        }).response.interact(Sense::click());
    if r.hovered() && !on { ui.painter().rect_stroke(r.rect, CornerRadius::same(RADIUS_CONTROL), Stroke::new(1.0_f32, t.border), egui::StrokeKind::Inside); }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn header(p: &ChatPage, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = theme(ui);
    let title = p.chats.iter().find(|c| c.id == p.conv.session()).map(|c| c.title.clone()).unwrap_or_else(|| if p.incognito() { extras::INCOGNITO.into() } else { "New chat".into() });
    let title = p.head().map(|h| h.name.clone()).unwrap_or(title);
    let (s, w) = if !p.connected { (Status::Warn, "Not connected".to_string()) }
        else if p.conv.busy() { (Status::Busy, "Working".to_string()) }
        else if p.status.is_empty() { (Status::Ok, "Ready".to_string()) } else { (Status::Ok, p.status.clone()) };
    // The badge fills the room it is given: give it just its own width, at the right.
    let bw = ui.painter().layout_no_wrap(w.clone(), egui::FontId::proportional(CAPTION), t.text).size().x + 40.0;
    // The chat memory meter and Size sit left of the badge.
    let mw = MEMORY_WIDTH + SPACE[2] + if p.conv.speed.is_some() { SPEED_WIDTH + SPACE[2] } else { 0.0 };
    // Chats working while the list is away, other than this one.
    let working = p.working.iter().filter(|s| s.as_str() != p.conv.session()).count();
    // An empty new chat has nothing to leave behind for another.
    let fresh = p.conv.chat.msgs.is_empty() && !p.incognito() && p.head().is_none() && !p.chats.iter().any(|c| c.id == p.conv.session());
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), HEAD_ROW), Layout::left_to_right(Align::Center), |ui| {
        if !fresh && button(ui, Btn::Ghost, Some("pen"), "New chat").on_hover_text("Start a new chat").clicked() { acts.push(Act::New); }
        if working > 0 { badge(ui, Status::Busy, &format!("{working} working")).on_hover_text("Other chats with a job running. The chat list at the left shows which."); }
        ui.add_space(SPACE[1]);
        ui.allocate_ui(Vec2::new((ui.available_width() - bw - mw - SPACE[2]).max(80.0), 32.0), |ui| {
            ui.add(egui::Label::new(strong(&title, TITLE).color(t.text)).truncate());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.allocate_ui(Vec2::new(bw, 24.0), |ui| { badge(ui, s, &w); });
            ui.add_space(SPACE[2]);
            if p.head().is_none() { size_picker(p, ui, acts); }
            memory_meter(p, ui);
            speed_readout(p, ui);
        });
    });
    ui.add_space(SPACE[1]);
    divider(ui);
    ui.add_space(SPACE[1]);
}

fn messages(p: &mut ChatPage, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = theme(ui);
    let stick = std::mem::replace(&mut p.stick, false);
    if p.conv.chat.msgs.is_empty() && p.conv.thinks.is_empty() {
        ui.add_space(ui.available_height() * 0.3);
        ui.vertical_centered(|ui| {
            if let Some(img) = icon(ui.ctx(), "talk", 32.0, t.muted) { ui.add(img); }
            ui.add_space(SPACE[2]);
            ui.label(strong("Start a conversation", SUBTITLE).color(t.text));
            ui.label(RichText::new("Ask a question or describe a task. Attach images, or raise Effort for larger jobs.").size(SMALL).color(t.muted));
        });
        return;
    }
    let items = p.conv.items();
    let now = Instant::now();
    let (plain, busy) = (p.plain, p.conv.busy());
    let can_speak = p.can_speak();
    let menus: HashMap<usize, Vec<MenuAct>> = (0..p.conv.chat.msgs.len()).map(|i| (i, extras::allowed(p.conv.session(), p.conv.menu(i, can_speak)))).filter(|(_, m)| !m.is_empty()).collect();
    let latest = p.conv.latest_answer();
    let links = p.file_links.then(|| p.editor.clone());
    let ChatPage { conv, md, editing, confirm_delete, .. } = p;
    let model::Conversation { chat, thinks, cards, pics, meta, receipts, decisions, undone, secrets, .. } = conv;
    ScrollArea::vertical().id_salt("chat-scroll").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let width = ui.available_width().min(820.0);
        for (k, it) in items.iter().enumerate() {
            ui.push_id(k, |ui| {
                ui.set_max_width(width);
                match it {
                    Item::Think(turn) => if let Some(th) = thinks.get(turn) { think_panel(ui, turn, th, now, plain, acts); },
                    Item::Answer(turn) => if let Some(a) = thinks.get(turn).and_then(|th| th.answer()) { markdown(ui, md, a); },
                    Item::Msg(i) => {
                        let m = &chat.msgs[*i];
                        match m.kind {
                            Kind::You | Kind::Bob if editing.as_ref().map(|e| e.0) == Some(*i) => {
                                if let Some((_, text)) = editing.as_mut() { edit_box(ui, *i, text, m.kind == Kind::You, acts); }
                            }
                            Kind::You | Kind::Bob => {
                                let r = ui.scope(|ui| {
                                    if m.kind == Kind::You { you(ui, &m.text, pics.get(i).copied().unwrap_or(0)); }
                                    else if m.text.trim().is_empty() {
                                        if busy && *i + 1 == chat.msgs.len() { ui.label(RichText::new("Working").size(SMALL).color(t.muted)); }
                                    } else if let (true, Some(ed)) = (m.kind == Kind::Bob, links.as_deref()) {
                                        markdown(ui, md, &model::link_file_lines(&m.text, ed));
                                    } else { markdown(ui, md, &m.text); }
                                    if let Some(x) = meta.get(i) { history_marks(ui, x, m.kind == Kind::You); }
                                    if let Some(d) = decisions.get(i) { decided(ui, *i, d); }
                                    if let Some(r) = receipts.get(i) { receipt(ui, *i, r, undone, acts); }
                                }).response;
                                if let Some(list) = menus.get(i) {
                                    let near = ui.rect_contains_pointer(r.rect.expand2(Vec2::new(0.0, 36.0)));
                                    let ask = *confirm_delete == Some(*i);
                                    msg_row(ui, *i, list, near || ask || latest == Some(*i), ask, m.kind == Kind::You, acts);
                                }
                            }
                            Kind::Step => line(ui, "check", &m.text, t.muted),
                            Kind::Note => line(ui, "thought", &m.text, t.muted),
                            Kind::Problem => problem(ui, &m.text),
                            Kind::Card => if let Some(c) = &m.card { if let Some(st) = cards.get_mut(&c.id) { card(ui, st, acts); } },
                        }
                    }
                }
            });
            ui.add_space(SPACE[2]);
        }
        for (i, x) in secrets.iter().enumerate() {
            ui.push_id(("secret", i), |ui| { ui.set_max_width(width); secret(ui, i, x, acts); });
            ui.add_space(SPACE[2]);
        }
        if stick { ui.scroll_to_cursor(Some(Align::BOTTOM)); }
    });
}

/// A password box: each one with a Copy button, until it is dismissed. Nothing here is saved.
fn secret(ui: &mut Ui, i: usize, x: &model::Secret, acts: &mut Vec<Act>) {
    let t = theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(strong(&x.title, BODY).color(t.text));
            for (k, text) in x.items.iter().enumerate() {
                ui.push_id(k, |ui| ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Label::new(RichText::new(text).monospace().size(BODY).color(t.text)).selectable(true));
                    let done = ui.id().with("copied");
                    let copied = ui.data(|d| d.get_temp::<bool>(done)).unwrap_or(false);
                    if button(ui, Btn::Ghost, None, if copied { "Copied" } else { "Copy" }).clicked() {
                        ui.ctx().copy_text(text.clone());
                        ui.data_mut(|d| d.insert_temp(done, true));
                    }
                }));
            }
            if !x.note.is_empty() { ui.label(RichText::new(&x.note).size(SMALL).color(t.muted)); }
            if button(ui, Btn::Ghost, None, "Dismiss").clicked() { acts.push(Act::HideSecret(i)); }
        });
}

/// What the assistant decided on its own, folded under its answer.
fn decided(ui: &mut Ui, i: usize, list: &[model::Decision]) {
    let t = theme(ui);
    let head = format!("Decided without asking ({})", list.len());
    egui::CollapsingHeader::new(RichText::new(head).size(SMALL).color(t.muted)).id_salt(("decided", i)).show(ui, |ui| {
        for d in list {
            ui.add(egui::Label::new(RichText::new(&d.pick).size(SMALL).color(t.text)).wrap().selectable(true));
            for (what, words) in [("Other options", &d.others), ("Why", &d.why), ("To change it", &d.change)] {
                if !words.is_empty() { ui.add(egui::Label::new(RichText::new(format!("{what}: {words}")).size(CAPTION).color(t.muted)).wrap().selectable(true)); }
            }
        }
    });
}

/// Jobs, the job receipt: what the job did, under its answer, with Open for a file and Undo while it can be put back.
fn receipt(ui: &mut Ui, i: usize, items: &[model::ReceiptItem], undone: &HashMap<String, String>, acts: &mut Vec<Act>) {
    let t = theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if let Some(img) = icon(ui.ctx(), "check", ICON_SMALL, t.muted) { ui.add(img); }
                ui.label(strong("What this job did", SMALL).color(t.text));
                ui.label(RichText::new(model::receipt_summary(items)).size(SMALL).color(t.muted));
            });
            for (k, it) in items.iter().enumerate() {
                ui.push_id(("receipt", i, k), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&it.what).size(SMALL).color(t.muted));
                        match it.kind.as_str() {
                            "page" => { ui.hyperlink_to(RichText::new(&it.text).size(SMALL), &it.text); }
                            _ => { ui.label(RichText::new(&it.text).size(SMALL).monospace().color(t.text)); }
                        }
                        if it.kind == "file" {
                            if button(ui, Btn::Ghost, None, "Open").on_hover_text("Open the file in its usual app").clicked() { acts.push(Act::OpenFile(it.text.clone())); }
                            if !it.undo.is_empty() {
                                match undone.get(&it.undo) {
                                    Some(said) => { ui.label(RichText::new(said).size(CAPTION).color(t.muted)); }
                                    None => if button(ui, Btn::Ghost, None, "Undo").on_hover_text("Put the file back as it was before this job, if it hasn't changed since").clicked() { acts.push(Act::UndoReceipt(it.undo.clone())); },
                                }
                            }
                        }
                    });
                });
            }
        });
}

/// "Edited" and the earlier versions of a saved message.
fn history_marks(ui: &mut Ui, x: &MsgMeta, yours: bool) {
    let t = theme(ui);
    if !x.edited && x.versions.is_empty() { return; }
    ui.with_layout(Layout::top_down(if yours { Align::Max } else { Align::Min }), |ui| {
        if x.edited { ui.label(RichText::new("Edited").size(CAPTION).color(t.muted)); }
        if !x.versions.is_empty() {
            let n = x.versions.len();
            egui::CollapsingHeader::new(RichText::new(format!("{} earlier version{}", n, if n == 1 { "" } else { "s" })).size(CAPTION).color(t.muted))
                .id_salt(("versions", &x.id)).show(ui, |ui| {
                    for (k, v) in x.versions.iter().enumerate().rev() {
                        ui.label(RichText::new(format!("Version {}", k + 1)).size(CAPTION).color(t.muted));
                        ui.add(egui::Label::new(RichText::new(v).size(SMALL).color(t.text)).wrap().selectable(true));
                    }
                });
        }
    });
}

/// The actions under a message. The row keeps its height, so the chat doesn't move when the pointer comes near.
fn msg_row(ui: &mut Ui, i: usize, list: &[MenuAct], shown: bool, confirm: bool, yours: bool, acts: &mut Vec<Act>) {
    let t = theme(ui);
    let layout = if yours { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 32.0), layout, |ui| {
        ui.set_min_height(32.0);
        if confirm {
            // In a right-to-left row the first item sits at the right: put the words last there.
            let words = if yours { "Delete this message and the reply to it?" } else { "Delete this reply?" };
            if !yours { ui.label(RichText::new(words).size(SMALL).color(t.text)); }
            if button(ui, Btn::Danger, None, "Delete").clicked() { acts.push(Act::DeleteYes(i)); }
            if button(ui, Btn::Ghost, None, "Cancel").clicked() { acts.push(Act::DeleteNo); }
            if yours { ui.label(RichText::new(words).size(SMALL).color(t.text)); }
            return;
        }
        if !shown { return; }
        ui.spacing_mut().item_spacing.x = SPACE[0];
        for &m in list {
            let icon_name = match m { MenuAct::ReadAloud => Some("speaker"), MenuAct::Edit => Some("pen"), MenuAct::UndoChanges => Some("prev"), _ => None };
            if button(ui, Btn::Ghost, icon_name, m.label()).clicked() { acts.push(Act::Menu(i, m)); }
        }
    });
}

/// Editing a message in place: yours is sent again (what came after it is kept as an earlier version); a reply's
/// words are only changed.
fn edit_box(ui: &mut Ui, i: usize, text: &mut String, yours: bool, acts: &mut Vec<Act>) {
    let t = theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.accent)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::TextEdit::multiline(text).id_salt(("edit", i)).desired_rows(3).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                if button(ui, Btn::Primary, None, if yours { "Save and send" } else { "Save" }).clicked() { acts.push(Act::EditSave(i)); }
                if button(ui, Btn::Ghost, None, "Cancel").clicked() { acts.push(Act::EditCancel); }
                ui.label(RichText::new(if yours { "The reply and everything after it are replaced. The current version is kept." } else { "Changes the words only. Nothing is sent." }).size(CAPTION).color(t.muted));
            });
        });
}

fn markdown(ui: &mut Ui, md: &mut CommonMarkCache, text: &str) {
    ui.scope(|ui| {
        ui.style_mut().override_text_style = Some(egui::TextStyle::Body);
        CommonMarkViewer::new().show(ui, md, text);
    });
}

fn you(ui: &mut Ui, text: &str, pics: usize) {
    let t = theme(ui);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        Frame::new().fill(t.surface2).corner_radius(CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| {
            ui.set_max_width(ui.available_width() * 0.75);
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.add(egui::Label::new(RichText::new(text).size(BODY).color(t.text)).wrap().selectable(true));
                if pics > 0 {
                    ui.horizontal(|ui| {
                        if let Some(img) = icon(ui.ctx(), "image", ICON_SMALL, t.muted) { ui.add(img); }
                        ui.label(RichText::new(format!("{} image{} attached", pics, if pics == 1 { "" } else { "s" })).size(CAPTION).color(t.muted));
                    });
                }
            });
        });
    });
}

fn line(ui: &mut Ui, icon_name: &str, text: &str, color: egui::Color32) {
    ui.horizontal_wrapped(|ui| {
        if let Some(img) = icon(ui.ctx(), icon_name, ICON_SMALL, color) { ui.add(img); }
        ui.label(RichText::new(text).size(SMALL).color(color));
    });
}

fn problem(ui: &mut Ui, text: &str) {
    let t = theme(ui);
    Frame::new().stroke(Stroke::new(1.0_f32, t.danger)).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        line(ui, "warning", text, t.danger);
    });
}

fn think_panel(ui: &mut Ui, turn: &str, th: &Think, now: Instant, plain: bool, acts: &mut Vec<Act>) {
    let t = theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let head = ui.horizontal(|ui| {
                if let Some(img) = icon(ui.ctx(), if th.open { "chevronDown" } else { "chevronRight" }, ICON_SMALL, t.muted) { ui.add(img); }
                let color = if !th.done && th.needs > 0 { t.accent } else { t.muted };
                ui.add(egui::Label::new(RichText::new(th.head(now, plain)).size(SMALL).color(color)).selectable(false));
                if !th.done {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.add(egui::Spinner::new().size(ICON_SMALL).color(t.accent)); });
                }
            }).response.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if th.open { "Hide the reasoning" } else { "Show the reasoning, steps and drafts" });
            if head.clicked() { acts.push(Act::Toggle(turn.to_string())); }
            if !th.open { return; }
            ui.add_space(SPACE[0]);
            divider(ui);
            if th.rows.is_empty() && th.trace.is_empty() { ui.label(RichText::new("No steps yet.").size(SMALL).color(t.muted)); }
            for r in &th.rows {
                let (name, color) = match (r.kind, r.answered) {
                    (RowKind::Step, _) => ("check", t.success),
                    (RowKind::Draft, _) => ("pen", t.muted),
                    (RowKind::Note, _) => ("thought", t.muted),
                    (RowKind::Fix, _) => ("warning", t.warning),
                    (RowKind::Wait, None) => ("hand", t.accent),
                    (RowKind::Wait, Some(true)) => ("check", t.success),
                    (RowKind::Wait, Some(false)) => ("close", t.danger),
                    (RowKind::Thought, _) => ("thought", t.muted),
                };
                // The model's reasoning, in full: the panel grows to fit it (no height cap, no inner scroll box).
                if r.kind == RowKind::Thought {
                    ui.horizontal_top(|ui| {
                        if let Some(img) = icon(ui.ctx(), name, ICON_SMALL, color) { ui.add(img); }
                        ui.vertical(|ui| {
                            ui.label(RichText::new("Reasoning").size(CAPTION).color(t.muted));
                            ui.add(egui::Label::new(RichText::new(r.text.trim()).size(SMALL).italics().color(t.muted)).wrap().selectable(true));
                        });
                    });
                    continue;
                }
                ui.horizontal_top(|ui| {
                    if let Some(img) = icon(ui.ctx(), name, ICON_SMALL, color) { ui.add(img); }
                    let text = if r.kind == RowKind::Draft { r.text.trim() } else { r.text.as_str() };
                    let rt = RichText::new(text).size(SMALL);
                    ui.add(egui::Label::new(if r.kind == RowKind::Draft { rt.color(t.muted) } else { rt.color(t.text) }).wrap().selectable(true));
                });
            }
            if !th.trace.is_empty() {
                ui.add_space(SPACE[0]);
                ui.label(strong("Steps", SMALL).color(t.muted));
                for (i, x) in th.trace.iter().enumerate() {
                    ui.label(RichText::new(format!("{}. {}", i + 1, model::trace_line(x))).size(CAPTION).color(t.muted));
                }
            }
        });
}

fn code_block(ui: &mut Ui, text: &str) {
    let t = theme(ui);
    Frame::new().fill(t.surface2).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::same(SPACE[1] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).monospace().color(t.text)).wrap().selectable(true));
        });
    });
}

fn s<'a>(v: &'a serde_json::Value, k: &str) -> &'a str { v.get(k).and_then(|x| x.as_str()).unwrap_or("") }

fn card(ui: &mut Ui, st: &mut CardState, acts: &mut Vec<Act>) {
    let t = theme(ui);
    let id = st.id().to_string();
    let ev = st.ev.clone();
    let answered = st.answer.clone();
    if st.is_offer() { offer_card(ui, st, acts); return; }
    // An answered card shrinks to one line, so a long job doesn't fill the chat with spent cards.
    if let (Some(a), true) = (&answered, ev.get("howto").and_then(|x| x.as_bool()) == Some(true)) {
        line(ui, if a.starts_with("Not") { "close" } else { "check" }, a, t.muted);
        return;
    }
    if let Some(a) = &answered {
        let what = model::clean(if s(&ev, "text").is_empty() { ev.pointer("/ask/question").and_then(|q| q.as_str()).unwrap_or("") } else { s(&ev, "text") });
        let what: String = what.chars().take(120).collect();
        line(ui, if ["Denied", "Closed", "No answer", "Not answered", "Stopped"].iter().any(|w| a.starts_with(w)) { "close" } else { "check" }, &format!("{a}: {what}"), t.muted);
        return;
    }
    if st.kind == CardKind::Walk { walk_card(ui, st, &id, acts); return; }
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, if answered.is_some() { t.border } else { t.accent }))
        .corner_radius(CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[3] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::splat(SPACE[1]);
            let howto = ev.get("howto").and_then(|x| x.as_bool()) == Some(true);
            let (lead, text) = if howto { ("Save as a how-to", s(&ev, "text").to_string()) } else { match st.kind {
                CardKind::Ask => ("Question", ev.pointer("/ask/question").and_then(|q| q.as_str()).unwrap_or(s(&ev, "text")).to_string()),
                CardKind::Steps => ("Approval needed", format!("{} steps for one job. {}", st.ticks.len(), s(&ev, "text"))),
                _ => ("Approval needed", s(&ev, "text").to_string()),
            } };
            ui.horizontal(|ui| {
                if let Some(img) = icon(ui.ctx(), if st.kind == CardKind::Ask { "help" } else { "lock" }, ICON_SMALL, t.accent) { ui.add(img); }
                ui.label(strong(lead, SMALL).color(t.muted));
            });
            ui.add(egui::Label::new(RichText::new(model::clean(&text)).size(BODY).color(t.text)).wrap());
            if howto {
                for (i, step) in ev["steps"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).enumerate() {
                    ui.label(RichText::new(format!("{}. {}", i + 1, model::clean(step))).size(SMALL).color(t.text));
                }
                ui.add_space(SPACE[0]);
                if let Some(a) = &answered { line(ui, "check", a, t.muted); return; }
                ui.horizontal_wrapped(|ui| {
                    if button(ui, Btn::Primary, None, "Save how-to").clicked() { acts.push(Act::Answer(id.clone(), "yes".into())); }
                    if button(ui, Btn::Ghost, None, "Not now").clicked() { acts.push(Act::Answer(id.clone(), "no".into())); }
                });
                ui.add(egui::TextEdit::singleline(&mut st.text).hint_text(format!("Name: {}", s(&ev, "name"))).desired_width(ui.available_width().min(420.0)));
                return;
            }

            // What exactly would happen.
            if let Some(nt) = ev.get("newTool") {
                ui.label(RichText::new(format!("New tool: {}", s(nt, "name"))).size(SMALL).color(t.text));
                if !s(nt, "what").is_empty() { ui.label(RichText::new(s(nt, "what")).size(SMALL).color(t.muted)); }
                if !s(nt, "code").is_empty() { code_block(ui, s(nt, "code")); }
            }
            if let Some(code) = ev.pointer("/mcp/code").and_then(|c| c.as_str()) { code_block(ui, code); }
            if !s(&ev, "diff").is_empty() { code_block(ui, s(&ev, "diff")); }
            if !s(&ev, "command").is_empty() && st.kind == CardKind::Plain {
                if ev.get("pack").is_some() || ev.get("mcp").is_some() {
                    egui::CollapsingHeader::new(RichText::new("Show details").size(SMALL)).id_salt(("cmd", &id)).show(ui, |ui| code_block(ui, s(&ev, "command")));
                } else { code_block(ui, s(&ev, "command")); }
            }
            for k in ["cwd", "where"] {
                if !s(&ev, k).is_empty() { ui.label(RichText::new(if k == "cwd" { format!("In {}", s(&ev, k)) } else { s(&ev, k).to_string() }).size(CAPTION).color(t.muted)); }
            }
            if ev.get("pack").is_some() { ui.label(RichText::new("From a tool pack made by someone else. Tools from packs always ask.").size(CAPTION).color(t.warning)); }
            if ev.pointer("/mcp/always").and_then(|a| a.as_bool()) == Some(true) { ui.label(RichText::new("This tool always asks.").size(CAPTION).color(t.warning)); }

            let open = answered.is_none();
            match st.kind {
                CardKind::Rows => ui.add_enabled_ui(open, |ui| ticks(ui, &ev["plan"], &mut st.ticks)).inner,
                CardKind::Steps => ui.add_enabled_ui(open, |ui| {
                    let list = ev["together"].as_array().cloned().unwrap_or_default();
                    for (i, it) in list.iter().enumerate() {
                        let mut on = st.ticks[i].on;
                        let label = format!("{}. {}", it.get("n").map(|n| n.to_string()).unwrap_or_default(), model::clean(s(it, "text")));
                        if ui.checkbox(&mut on, RichText::new(label).size(SMALL)).changed() {
                            st.ticks[i].on = on;
                            for r in st.step_rows[i].iter_mut().filter(|r| !r.blocked) { r.on = on; }
                        }
                        if !s(it, "command").is_empty() { ui.indent(("cmd", i), |ui| code_block(ui, s(it, "command"))); }
                        if let Some(plan) = it.get("plan").filter(|p| p.is_array()) {
                            ui.indent(("rows", i), |ui| ticks(ui, plan, &mut st.step_rows[i]));
                            if !st.step_rows[i].is_empty() { st.ticks[i].on = st.step_rows[i].iter().any(|r| r.on); }
                        }
                    }
                    ui.label(RichText::new("Untick anything you don't want. Anything not on this list still asks on its own.").size(CAPTION).color(t.muted));
                }).inner,
                _ => {}
            }

            ui.add_space(SPACE[0]);
            if let Some(a) = &answered { line(ui, "check", a, t.muted); return; }
            match st.kind {
                CardKind::Ask => {
                    ui.horizontal_wrapped(|ui| {
                        for c in ev.pointer("/ask/choices").and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| c.as_str()) {
                            if button(ui, Btn::Secondary, None, c).clicked() { acts.push(Act::Answer(id.clone(), format!("pick:{}", c))); }
                        }
                    });
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut st.text).hint_text("Something else").desired_width((ui.available_width() - 90.0).max(120.0)));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let typed = st.text.trim().to_string();
                        if (button(ui, Btn::Primary, None, "Send").clicked() || enter) && !typed.is_empty() { acts.push(Act::Answer(id.clone(), format!("pick:{}", typed))); }
                    });
                }
                CardKind::Elsewhere => {
                    ui.label(RichText::new("This card has a list to sort. Answer it in the Bob window for now.").size(SMALL).color(t.muted));
                    if button(ui, Btn::Ghost, None, "Deny").clicked() { acts.push(Act::Answer(id.clone(), "no".into())); }
                }
                _ => {
                    ui.horizontal_wrapped(|ui| {
                        let yes = match st.kind {
                            CardKind::Rows => { let n = st.picked_rows().len(); if n == 0 { "Nothing ticked".to_string() } else { format!("Allow ticked ({})", n) } }
                            CardKind::Steps => if st.all_ticked() { "Allow all".into() } else { let n = st.picked_steps().len(); if n == 0 { "Nothing ticked".into() } else { format!("Allow ticked ({} of {})", n, st.ticks.len()) } },
                            _ => if s(&ev, "button").is_empty() { if s(&ev, "command").is_empty() { "Allow".into() } else { "Run".into() } } else { s(&ev, "button").to_string() },
                        };
                        let can = !yes.starts_with("Nothing");
                        if ui.add_enabled_ui(can, |ui| button(ui, Btn::Primary, None, &yes)).inner.clicked() { acts.push(Act::Answer(id.clone(), "yes".into())); }
                        if ev.get("allowAll").and_then(|x| x.as_bool()) == Some(true) && button(ui, Btn::Secondary, None, "Allow the rest of this job").clicked() { acts.push(Act::Answer(id.clone(), "all".into())); }
                        if ev.get("today").and_then(|x| x.as_bool()) == Some(true) && button(ui, Btn::Secondary, None, "Allow here today").on_hover_text("This exact command, in this folder, runs without asking until midnight").clicked() { acts.push(Act::Answer(id.clone(), "today".into())); }
                        if button(ui, Btn::Ghost, None, if st.kind == CardKind::Steps { "Deny all" } else { "Deny" }).clicked() { acts.push(Act::Answer(id.clone(), "no".into())); }
                    });
                    ui.add(egui::TextEdit::singleline(&mut st.text).hint_text("Reason if you deny (optional)").desired_width(ui.available_width().min(420.0)));
                }
            }
        });
}

/// Steps only you can do, one at a time: what to do, Open for its page, a box for a value or a key, Run or Copy for a
/// command, then Done, Back or Stop. A key goes to the locked store and never into the chat.
fn walk_card(ui: &mut Ui, st: &mut CardState, id: &str, acts: &mut Vec<Act>) {
    let t = theme(ui);
    let step = st.walk_step().clone();
    let (at, all) = (st.walk.at, st.walk_len());
    let n = step["n"].as_u64().unwrap_or(at as u64 + 1);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.accent)).corner_radius(CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[3] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::splat(SPACE[1]);
        ui.horizontal(|ui| {
            if let Some(img) = icon(ui.ctx(), "hand", ICON_SMALL, t.accent) { ui.add(img); }
            ui.label(strong(&model::clean(s(&st.ev["walk"], "title")), SMALL).color(t.muted));
            ui.label(RichText::new(format!("Step {} of {all}", at + 1)).size(SMALL).color(t.muted));
        });
        ui.label(strong(&model::clean(s(&step, "title")), BODY).color(t.text));
        ui.add(egui::Label::new(RichText::new(model::clean(s(&step, "do"))).size(BODY).color(t.text)).wrap().selectable(true));
        let url = s(&step, "url");
        if !url.is_empty() {
            let place = url.split("//").nth(1).and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("the settings page");
            if button(ui, Btn::Secondary, None, &format!("Open {place}")).on_hover_text(url).clicked() { acts.push(Act::OpenFile(url.to_string())); }
        }
        let run = s(&step, "run");
        if !run.is_empty() {
            code_block(ui, run);
            ui.horizontal(|ui| {
                if ui.add_enabled_ui(!st.walk.waiting, |ui| button(ui, Btn::Secondary, None, if st.walk.ran.contains_key(&n) { "Run again" } else { "Run" })).inner.clicked() { acts.push(Act::WalkRun(id.into())); }
                if button(ui, Btn::Ghost, None, "Copy").clicked() { ui.ctx().copy_text(run.to_string()); st.walk.msg = "Copied.".into(); }
            });
            if let Some(line) = st.walk.ran.get(&n) { ui.add(egui::Label::new(RichText::new(line).size(SMALL).color(t.muted)).wrap()); }
        }
        let (ask, secret) = (s(&step, "ask"), s(&step, "secret"));
        let mut enter = false;
        if !ask.is_empty() {
            ui.label(RichText::new(model::clean(ask)).size(SMALL).color(t.text));
            let r = ui.add_enabled(!st.walk.waiting, egui::TextEdit::singleline(&mut st.text).id_salt(("walk", id, n)).password(!secret.is_empty()).char_limit(8192).desired_width(ui.available_width().min(420.0)));
            enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !secret.is_empty() {
                let words = if st.walk.saved.contains(secret) { "Saved. Leave the box empty to keep it." } else { "Saved locked on this computer. The assistant never sees it." };
                ui.label(RichText::new(words).size(CAPTION).color(t.muted));
            }
        }
        if step["final"] == true { ui.label(RichText::new("This step can't be undone.").size(SMALL).color(t.warning)); }
        if !st.walk.msg.is_empty() { ui.add(egui::Label::new(RichText::new(&st.walk.msg).size(SMALL).color(t.text)).wrap()); }
        ui.add_space(SPACE[0]);
        ui.horizontal(|ui| {
            let words = if at + 1 == all { "Done, finish" } else { "Done, next" };
            if ui.add_enabled_ui(!st.walk.waiting, |ui| button(ui, Btn::Primary, None, words)).inner.clicked() || enter { acts.push(Act::WalkDone(id.into())); }
            if at > 0 && button(ui, Btn::Secondary, None, "Back").clicked() { acts.push(Act::WalkBack(id.into())); }
            if button(ui, Btn::Ghost, None, "Stop").on_hover_text("Stop here. The assistant hears which steps were done and carries on with what it can.").clicked() { acts.push(Act::Answer(id.into(), "no".into())); }
        });
    });
}

/// An offer (Hire it, Set it up, Switch it on...): what it does and costs, one button to take it and one to leave it.
fn offer_card(ui: &mut Ui, st: &CardState, acts: &mut Vec<Act>) {
    let t = theme(ui);
    if let Some(a) = &st.answer { line(ui, if a.starts_with("Not") { "close" } else { "check" }, a, t.muted); return; }
    let Some(o) = model::offer_of(&st.ev) else { return };
    let id = st.id().to_string();
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.accent)).corner_radius(CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[3] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::splat(SPACE[1]);
        ui.horizontal(|ui| {
            if let Some(img) = icon(ui.ctx(), "help", ICON_SMALL, t.accent) { ui.add(img); }
            ui.label(strong(o.lead, SMALL).color(t.muted));
        });
        ui.add(egui::Label::new(RichText::new(&o.text).size(BODY).color(t.text)).wrap());
        for l in &o.lines { ui.add(egui::Label::new(RichText::new(l).size(SMALL).color(t.muted)).wrap()); }
        for l in &o.warn { line(ui, "warning", l, t.warning); }
        if !o.blocked.is_empty() { line(ui, "warning", &o.blocked, t.danger); }
        ui.add_space(SPACE[0]);
        ui.horizontal(|ui| {
            if ui.add_enabled_ui(o.blocked.is_empty(), |ui| button(ui, Btn::Primary, None, &o.yes)).inner.clicked() { acts.push(Act::Answer(id.clone(), "yes".into())); }
            if button(ui, Btn::Ghost, None, "Not now").clicked() { acts.push(Act::Answer(id.clone(), "no".into())); }
        });
    });
}

/// File rows to tick: what, from, to; blocked rows greyed with their reason.
fn ticks(ui: &mut Ui, plan: &serde_json::Value, rows: &mut [model::Tick]) {
    let t = theme(ui);
    let ops: HashMap<&str, &str> = [("move", "Move"), ("copy", "Copy"), ("delete", "Delete"), ("rename", "Rename"), ("write", "Write"), ("mkdir", "Create folder")].into();
    for (i, r) in plan.as_array().into_iter().flatten().enumerate() {
        let Some(tk) = rows.get_mut(i) else { break };
        ui.add_enabled_ui(!tk.blocked, |ui| {
            ui.horizontal_top(|ui| {
                ui.checkbox(&mut tk.on, "");
                ui.vertical(|ui| {
                    let op = s(r, "op");
                    let what = ops.get(op).copied().unwrap_or(op);
                    let to = if s(r, "to").is_empty() { String::new() } else { format!(" to {}", s(r, "to")) };
                    ui.add(egui::Label::new(RichText::new(format!("{} {}{}", what, s(r, "from"), to)).size(SMALL).color(t.text)).wrap());
                    if !s(r, "note").is_empty() { ui.label(RichText::new(s(r, "note")).size(CAPTION).color(t.muted)); }
                    if !s(r, "blocked").is_empty() { ui.label(RichText::new(format!("Blocked: {}", s(r, "blocked"))).size(CAPTION).color(t.danger)); }
                });
            });
        });
    }
}

fn composer(p: &mut ChatPage, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = theme(ui);
    ui.spacing_mut().item_spacing = Vec2::splat(SPACE[1]);
    if let Some((text, bad)) = &p.note {
        line(ui, if *bad { "warning" } else { "bell" }, text, if *bad { t.danger } else { t.muted });
    }
    if extras::sum_up_row(p, ui) { acts.push(Act::SumUp); }
    // Jobs, the time limit: a thin bar for the running job, with the minutes left.
    if let Some((from, ends)) = p.conv.clock {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let used = (now.saturating_sub(from) as f32 / ends.saturating_sub(from).max(1) as f32).clamp(0.0, 1.0);
        let words = model::clock_text(ends, now);
        ui.horizontal(|ui| {
            ui.add(egui::ProgressBar::new(used).desired_width(160.0).desired_height(4.0)).on_hover_text(&words);
            ui.label(RichText::new(&words).size(CAPTION).color(t.muted));
        });
        ui.ctx().request_repaint_after(Duration::from_secs(5));
    }
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !p.attach.is_empty() || p.uploading > 0 {
                ui.horizontal_wrapped(|ui| {
                    for (i, a) in p.attach.iter().enumerate() {
                        Frame::new().fill(t.surface2).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::symmetric(SPACE[1] as i8, 2)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(img) = icon(ui.ctx(), "image", ICON_SMALL, t.muted) { ui.add(img); }
                                ui.label(RichText::new(format!("{} · {}", a.name, model::size_text(a.bytes))).size(CAPTION).color(t.text));
                                if let Some(img) = icon(ui.ctx(), "close", ICON_SMALL, t.muted) {
                                    if ui.add(img.sense(Sense::click())).on_hover_text("Remove").clicked() { acts.push(Act::Drop(i)); }
                                }
                            });
                        });
                    }
                    if p.uploading > 0 { ui.label(RichText::new(format!("Uploading {}", p.uploading)).size(CAPTION).color(t.muted)); }
                });
            }
            let r = ui.add(egui::TextEdit::multiline(&mut p.input).id_salt("chat-input").hint_text("Message").desired_rows(2)
                .desired_width(f32::INFINITY).frame(Frame::NONE).return_key(None));
            let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
            if enter { if p.input.ends_with('\n') { p.input.pop(); } acts.push(Act::Send); r.request_focus(); }
            // On a line of its own: the row below is full.
            if p.head().is_none() && !p.conv.rented.is_empty() {
                let (label, tip) = if p.conv.rent_on { ("Rented GPU: On", format!("Your messages run on {}. The chat and any files you attach go to that service, and it costs money. Press to run on this computer again.", p.conv.rented)) }
                    else { ("Rented GPU: Off", format!("Press to run your messages on {}. It costs money and sends the chat to that service; a card asks you first.", p.conv.rented)) };
                if button(ui, if p.conv.rent_on { Btn::Secondary } else { Btn::Ghost }, None, label).on_hover_text(tip).clicked() { acts.push(Act::Rent); }
            }
            ui.horizontal(|ui| {
                if button(ui, Btn::Ghost, Some("attach"), "Attach").on_hover_text("Attach PNG, JPEG or WebP images, up to 4 per message and 15 MB each. You can also drop them on the window.").clicked() { acts.push(Act::Attach); }
                effort_picker(p, ui);
                answers_picker(p, ui, acts);
                if p.can_speak() {
                    let (label, tip) = if p.read_replies { ("Read aloud: On", "Each finished reply in this chat is read aloud. Press to turn it off.") } else { ("Read aloud: Off", "Press to have each finished reply in this chat read aloud with the brain's voice.") };
                    // The buttons on the right come first: with little room this is only its icon, and with none it waits.
                    let right = if p.conv.busy() { if p.soft_stop { 250.0 } else { 90.0 } } else { 180.0 };
                    let room = ui.available_width() - right;
                    if room > 36.0 {
                        let words = if room > 150.0 { label } else { "" };
                        let kind = if p.read_replies && words.is_empty() { Btn::Secondary } else { Btn::Ghost };
                        if button(ui, kind, Some("speaker"), words).on_hover_text(tip).clicked() { acts.push(Act::ReadToggle); }
                    }
                    if p.reading() && button(ui, Btn::Ghost, Some("close"), "Stop reading").clicked() { acts.push(Act::StopReading); }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if p.conv.busy() {
                        if button(ui, Btn::Secondary, Some("close"), "Stop").on_hover_text("Stop the reply being written").clicked() { acts.push(Act::Stop); }
                        if p.soft_stop && button(ui, Btn::Ghost, None, "Stop after this step").on_hover_text("Let the step running now finish and keep its result, then answer with what there is").clicked() { acts.push(Act::StopAfter); }
                    } else {
                        let can = !p.input.trim().is_empty() && p.uploading == 0;
                        if ui.add_enabled_ui(can, |ui| button(ui, Btn::Primary, None, "Send")).inner.on_hover_text("Enter sends. Shift+Enter starts a new line.").clicked() { acts.push(Act::Send); }
                    }
                    if p.can_speak() {
                        if p.dictating {
                            if button(ui, Btn::Primary, Some("mic"), "Stop and send").on_hover_text("Stops recording and sends what you said").clicked() { acts.push(Act::Dictate); }
                            // A small meter: how loud the microphone is now.
                            let (r, _) = ui.allocate_exact_size(Vec2::new(48.0, 6.0), Sense::hover());
                            ui.painter().rect_filled(r, CornerRadius::same(3), t.surface2);
                            let mut lit = r; lit.set_width(r.width() * p.mic_level().clamp(0.0, 1.0));
                            ui.painter().rect_filled(lit, CornerRadius::same(3), t.accent);
                        } else if !p.conv.busy() && button(ui, Btn::Ghost, Some("mic"), "Dictate").on_hover_text("Press, speak, then press Stop and send. The brain transcribes it.").clicked() { acts.push(Act::Dictate); }
                    }
                });
            });
        });
}

/// Room the meter and the Size picker take in the header.
const MEMORY_WIDTH: f32 = 220.0;

/// Size: the chat memory for this chat's model, next to the meter that shows how full it is.
fn size_picker(p: &ChatPage, ui: &mut Ui, acts: &mut Vec<Act>) {
    let mut pick = p.size;
    let r = egui::ComboBox::from_id_salt("size").width(96.0)
        .selected_text(RichText::new(model::size_label(p.size)).size(SMALL))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut pick, None, RichText::new("Automatic").size(SMALL)).on_hover_text("Lightsmith picks the size.");
            for n in model::SIZES {
                ui.selectable_value(&mut pick, Some(n), RichText::new(model::tokens_text(n)).size(SMALL));
            }
        });
    r.response.on_hover_text(model::size_tip(p.size, p.conv.fill));
    if pick != p.size { acts.push(Act::Size(pick)); }
}

/// How full the chat memory was on the last reply: a thin bar and its share, the full words on hover.
/// Room the speed readout takes in the header.
const SPEED_WIDTH: f32 = 84.0;

/// The last reply's speed: the generation speed (or the reply's time when the engine gave none), with every number
/// on hover (model.rs `Speed::detail`). Read from what the engine already sent: it costs no speed.
fn speed_readout(p: &ChatPage, ui: &mut Ui) {
    let Some(sp) = &p.conv.speed else { return };
    let t = theme(ui);
    ui.add_space(SPACE[2]);
    ui.label(RichText::new(sp.label()).size(CAPTION).color(t.muted)).on_hover_text(sp.detail());
}

fn memory_meter(p: &ChatPage, ui: &mut Ui) {
    let Some(f) = p.conv.fill else { return };
    let t = theme(ui);
    let share = f.share().clamp(0.0, 1.0);
    let colour = if share >= 0.9 { t.danger } else { t.accent };
    let tip = format!("{}. {}", f.text(), model::MEMORY_TIP);
    // Drawn right to left (the header's layout): the share, then the bar to its left.
    ui.label(RichText::new(format!("Memory {}%", (share * 100.0).round() as u64)).size(CAPTION).color(t.muted)).on_hover_text(tip.clone());
    let (r, resp) = ui.allocate_exact_size(Vec2::new(48.0, 6.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(3), t.surface2);
    let mut lit = r;
    lit.set_width(r.width() * share);
    ui.painter().rect_filled(lit, CornerRadius::same(3), colour);
    resp.on_hover_text(tip);
}

/// Who answers in this chat: Automatic, or one specialist for every message.
fn answers_picker(p: &ChatPage, ui: &mut Ui, acts: &mut Vec<Act>) {
    if p.answers.choices.is_empty() { return; }
    let mut pick = p.answers.hat.clone();
    let r = egui::ComboBox::from_id_salt("answers").width(150.0)
        .selected_text(RichText::new(format!("Answers: {}", p.answers.label())).size(SMALL))
        .show_ui(ui, |ui| {
            for (id, label) in &p.answers.choices { ui.selectable_value(&mut pick, id.clone(), RichText::new(label).size(SMALL)); }
        });
    r.response.on_hover_text("Who answers in this chat. Automatic: the assistant answers, and hands a job to a specialist when one fits. A specialist: every message in this chat goes straight to it.");
    if pick != p.answers.hat { acts.push(Act::Answers(pick)); }
}

fn effort_picker(p: &mut ChatPage, ui: &mut Ui) {
    let t = theme(ui);
    let locked = p.conv.gaming == Some(true);
    let now = p.effort_now();
    let solo = p.solo;
    ui.add_enabled_ui(!locked, |ui| {
        let r = egui::ComboBox::from_id_salt("effort").width(170.0)
            .selected_text(RichText::new(format!("Effort: {}", now.label())).size(SMALL))
            .show_ui(ui, |ui| {
                for e in Effort::ALL {
                    let text = if e.tuning() { format!("{}  (in tuning)", e.label()) } else { e.label() };
                    ui.selectable_value(&mut p.effort, e, RichText::new(text).size(SMALL)).on_hover_text(e.tip(solo));
                }
            });
        r.response.on_hover_text(if locked { model::GAMING_HINT.to_string() } else { format!("Effort {}: {}", now.label(), now.tip(solo)) });
    });
    let _ = t;
}
