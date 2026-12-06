// Draws the Projects page from its state (lib.rs, model.rs). Built only from the ui crate's tokens and components:
// no colour or size of its own, line icons only, no emoji.
use crate::model::{self, Fade, Hit, HitKind, Topic, TopicMsg};
use crate::{Forget, ProjectsPage, Rename, Tab};
use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};
use lightsmith_shell::Ctx;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{button, heading, search, strong, theme, Kind as Btn};

/// Things pressed this frame, done once drawing is over.
enum Act {
    Tab(Tab), Typed, Select(String), OpenChat(String), OpenHit(Hit), PinChat(String, bool), PinTopic(String, bool),
    SaveNote(String), Accept(String), StartRename(String), Rename, CancelRename, Merge(String, String), Move(TopicMsg, String),
    Fade(String, Option<Fade>), AskForget(String, bool), Forget, CancelForget, SortNow, Dismiss,
}

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

pub fn show(p: &mut ProjectsPage, ui: &mut Ui, cx: &mut Ctx) {
    let t = theme(ui);
    let mut acts: Vec<Act> = vec![];
    let now = now_ms();

    ui.horizontal(|ui| {
        ui.label(strong("Projects", TITLE).color(t.text));
        ui.add_space(SPACE[3]);
        if let Some(tab) = tabs(ui, p.tab, p.in_search()) { acts.push(Act::Tab(tab)); }
    });
    ui.add_space(SPACE[2]);
    if search(ui, &mut p.query, "Search chats, topics and notes").changed() { acts.push(Act::Typed); }
    if let Some((text, problem)) = p.note.clone() {
        ui.add_space(SPACE[1]);
        ui.horizontal(|ui| {
            ui.label(RichText::new(text).size(SMALL).color(if problem { t.danger } else { t.muted }));
            if button(ui, Btn::Ghost, None, "Dismiss").clicked() { acts.push(Act::Dismiss); }
        });
    }
    ui.add_space(SPACE[2]);

    if p.in_search() { results(p, ui, now, &mut acts); }
    else {
        match p.tab {
            Tab::Topics => topics(p, ui, now, &mut acts),
            Tab::Chats => chats(p, ui, now, &mut acts),
        }
    }

    for a in acts {
        match a {
            Act::Tab(tab) => { p.tab = tab; p.query.clear(); p.search_now(cx); }
            Act::Typed => p.typed(),
            Act::Select(id) => p.select(&id, cx),
            Act::OpenChat(id) => p.open_chat(&id, cx),
            Act::OpenHit(h) => p.open_hit(&h, cx),
            Act::PinChat(id, on) => p.pin_chat(&id, on, cx),
            Act::PinTopic(id, on) => p.pin_topic(&id, on, cx),
            Act::SaveNote(id) => p.save_note(&id, cx),
            Act::Accept(id) => p.accept(&id, cx),
            Act::StartRename(id) => {
                if let Some(tp) = p.topic(&id) { p.renaming = Some(Rename { id: id.clone(), name: tp.name.clone(), project: tp.project.clone() }); p.forgetting = None; }
            }
            Act::Rename => p.rename(cx),
            Act::CancelRename => p.renaming = None,
            Act::Merge(id, into) => p.merge(&id, &into, cx),
            Act::Move(m, to) => p.move_msg(&m, &to, cx),
            Act::Fade(id, f) => p.fade(&id, f, cx),
            Act::AskForget(id, all) => p.ask_forget(&id, all, cx),
            Act::Forget => p.forget(cx),
            Act::CancelForget => p.forgetting = None,
            Act::SortNow => p.sort_now(cx),
            Act::Dismiss => p.note = None,
        }
    }
}

/// Topics and Chats as a two-part switch. Returns the part pressed.
fn tabs(ui: &mut Ui, on: Tab, dim: bool) -> Option<Tab> {
    let t = theme(ui);
    let mut out = None;
    Frame::new().fill(t.surface2).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::same(3)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (tab, word) in [(Tab::Topics, "Topics"), (Tab::Chats, "Chats")] {
                let sel = tab == on && !dim;
                let g = ui.painter().layout_no_wrap(word.to_string(), egui::FontId::proportional(BODY), t.text);
                let (rect, r) = ui.allocate_exact_size(Vec2::new(g.size().x + SPACE[3] * 2.0, 26.0), Sense::click());
                if sel { ui.painter().rect(rect, CornerRadius::same(RADIUS_CONTROL - 2), t.surface, Stroke::new(1.0_f32, t.border), egui::StrokeKind::Inside); }
                let col = if sel || r.hovered() { t.text } else { t.muted };
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, word, egui::FontId::proportional(BODY), col);
                r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, word));
                if r.clicked() { out = Some(tab); }
                r.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        });
    });
    out
}

fn muted(ui: &mut Ui, text: &str) { let t = theme(ui); ui.label(RichText::new(text).size(SMALL).color(t.muted)); }

/// A row in a list: selected rows are filled, others show a border on hover.
fn list_row(ui: &mut Ui, on: bool, body: impl FnOnce(&mut Ui)) -> egui::Response {
    let t = theme(ui);
    let fill = if on { t.surface2 } else { egui::Color32::TRANSPARENT };
    let r = Frame::new().fill(fill).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8))
        .show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); }).response.interact(Sense::click());
    if r.hovered() && !on { ui.painter().rect_stroke(r.rect, CornerRadius::same(RADIUS_CONTROL), Stroke::new(1.0_f32, t.border), egui::StrokeKind::Inside); }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A bordered card on the page surface.
fn card<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let t = theme(ui);
    Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::symmetric(SPACE[3] as i8, SPACE[2] as i8)).show(ui, |ui| { ui.set_width(ui.available_width()); body(ui) }).inner
}

/// A small label naming what a result is.
fn tag(ui: &mut Ui, word: &str) {
    let t = theme(ui);
    Frame::new().fill(t.surface2).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(6, 1)).show(ui, |ui| {
        ui.label(RichText::new(word).size(CAPTION).color(t.muted));
    });
}

// ---------- Topics ----------

fn topics(p: &mut ProjectsPage, ui: &mut Ui, now: u64, acts: &mut Vec<Act>) {
    let t = theme(ui);
    if !p.topics_loaded { muted(ui, "Loading topics."); return; }
    if p.topics.is_empty() {
        card(ui, |ui| {
            ui.label(strong("No topics yet", SUBTITLE).color(t.text));
            ui.add_space(SPACE[0]);
            muted(ui, "Topics are filed from your chats while the assistant is idle, once Housekeeping is on (Settings, Housekeeping). You can also sort them now.");
            ui.add_space(SPACE[2]);
            if button(ui, Btn::Primary, None, "Sort chats into topics").clicked() { acts.push(Act::SortNow); }
        });
        return;
    }
    egui::Panel::left("topic-list").resizable(false).exact_size(300.0)
        .frame(Frame::new().inner_margin(Margin { left: 0, right: SPACE[3] as i8, top: 0, bottom: 0 }))
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                muted(ui, &model::plural(p.topics.len() as u64, "topic"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Btn::Ghost, None, "Sort chats now").on_hover_text("File recent chats into topics now").clicked() { acts.push(Act::SortNow); }
                });
            });
            ScrollArea::vertical().id_salt("topic-list-scroll").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]);
                for (group, list) in model::groups(&p.topics) {
                    heading(ui, &group);
                    for tp in list {
                        let on = p.selected.as_deref() == Some(tp.id.as_str());
                        let r = list_row(ui, on, |ui| {
                            ui.add(egui::Label::new(RichText::new(&tp.name).size(BODY).color(t.text)).truncate().selectable(false));
                            ui.horizontal(|ui| {
                                if tp.pinned { ui.label(RichText::new("Pinned").size(CAPTION).color(t.accent)); }
                                ui.add(egui::Label::new(RichText::new(tp.line()).size(CAPTION).color(t.muted)).truncate().selectable(false));
                            });
                        });
                        if r.clicked() { acts.push(Act::Select(tp.id.clone())); }
                    }
                }
            });
        });
    egui::CentralPanel::default().frame(Frame::new()).show_inside(ui, |ui| {
        let Some(tp) = p.selected.clone().and_then(|id| p.topic(&id).cloned()) else { muted(ui, "Choose a topic to see where it came up."); return };
        detail(p, &tp, ui, now, acts);
    });
}

fn detail(p: &mut ProjectsPage, tp: &Topic, ui: &mut Ui, now: u64, acts: &mut Vec<Act>) {
    let t = theme(ui);
    ui.horizontal(|ui| {
        ui.allocate_ui(Vec2::new((ui.available_width() - 120.0).max(120.0), 32.0), |ui| {
            ui.add(egui::Label::new(strong(&tp.name, TITLE).color(t.text)).truncate());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (word, hint) = if tp.pinned { ("Unpin", "Housekeeping may tidy or forget it again") } else { ("Pin", "Housekeeping never tidies or forgets a pinned topic") };
            if button(ui, Btn::Secondary, None, word).on_hover_text(hint).clicked() { acts.push(Act::PinTopic(tp.id.clone(), !tp.pinned)); }
        });
    });
    let mut meta = model::topic_meta(tp, now);
    if !tp.project.is_empty() { meta = if meta.is_empty() { tp.project.clone() } else { format!("{} · {}", tp.project, meta) }; }
    if tp.pinned { meta = if meta.is_empty() { "Pinned".into() } else { format!("Pinned · {}", meta) }; }
    muted(ui, &meta);
    ui.add_space(SPACE[2]);

    ScrollArea::vertical().id_salt("topic-detail-scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        card(ui, |ui| {
            ui.label(strong("Where it landed", BODY).color(t.text));
            muted(ui, "Your own summary of where this stands. It is kept when chats are tidied away.");
            ui.add_space(SPACE[1]);
            // A draft is kept only while it differs from the saved note, so a note changed elsewhere shows as it is.
            let mut text = p.drafts.get(&tp.id).cloned().unwrap_or_else(|| tp.note.clone());
            ui.add(egui::TextEdit::multiline(&mut text).desired_rows(4).desired_width(f32::INFINITY).char_limit(1500).hint_text("No note yet."));
            let changed = text != tp.note;
            if changed { p.drafts.insert(tp.id.clone(), text); } else { p.drafts.remove(&tp.id); }
            ui.add_space(SPACE[1]);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(changed, |ui| { if button(ui, Btn::Primary, None, "Save note").clicked() { acts.push(Act::SaveNote(tp.id.clone())); } });
                if changed { muted(ui, "Not saved."); }
            });
            if let Some(s) = &tp.suggested {
                ui.add_space(SPACE[2]);
                Frame::new().fill(t.surface2).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Suggested update").size(SMALL).color(t.text));
                    muted(ui, "Not applied, because you edited the note yourself.");
                    ui.label(RichText::new(s).size(BODY).color(t.text));
                    ui.add_space(SPACE[1]);
                    if button(ui, Btn::Secondary, None, "Use suggestion").clicked() { acts.push(Act::Accept(tp.id.clone())); }
                });
            }
            if !tp.open.is_empty() {
                ui.add_space(SPACE[2]);
                ui.label(strong("Still open", BODY).color(t.text));
                for o in &tp.open { ui.label(RichText::new(format!("•  {}", o)).size(BODY).color(t.text)); }
            }
        });
        ui.add_space(SPACE[2]);
        manage(p, tp, ui, acts);
        ui.add_space(SPACE[2]);
        came_up(p, tp, ui, now, acts);
    });
}

fn manage(p: &mut ProjectsPage, tp: &Topic, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = theme(ui);
    card(ui, |ui| {
        ui.label(strong("Organise", BODY).color(t.text));
        ui.add_space(SPACE[1]);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(SPACE[2], SPACE[1]);
            if button(ui, Btn::Secondary, Some("pen"), "Rename").clicked() { acts.push(Act::StartRename(tp.id.clone())); }
            let others: Vec<&Topic> = p.topics.iter().filter(|x| x.id != tp.id).collect();
            if !others.is_empty() {
                egui::ComboBox::from_id_salt(("merge", &tp.id)).selected_text("Merge into another topic").width(200.0).show_ui(ui, |ui| {
                    for o in others { if ui.selectable_label(false, o.full_name()).clicked() { acts.push(Act::Merge(tp.id.clone(), o.id.clone())); } }
                }).response.on_hover_text("Moves its messages and note into the topic you pick");
            }
            let shown = tp.fade.as_ref().map(|f| format!("Forget after {} unused", f.label())).unwrap_or_else(|| "Keep until forgotten".into());
            egui::ComboBox::from_id_salt(("fade", &tp.id)).selected_text(shown).width(200.0).show_ui(ui, |ui| {
                if ui.selectable_label(tp.fade.is_none(), "Keep until forgotten").clicked() && tp.fade.is_some() { acts.push(Act::Fade(tp.id.clone(), None)); }
                for f in model::fade_choices() {
                    let on = tp.fade.as_ref() == Some(&f);
                    if ui.selectable_label(on, format!("Forget after {} unused", f.label())).clicked() && !on { acts.push(Act::Fade(tp.id.clone(), Some(f))); }
                }
            }).response.on_hover_text("With Housekeeping on, you are asked before an unused topic is forgotten");
            if button(ui, Btn::Secondary, None, "Forget").clicked() { acts.push(Act::AskForget(tp.id.clone(), false)); }
        });
        if let Some(r) = p.renaming.as_mut().filter(|r| r.id == tp.id) {
            ui.add_space(SPACE[2]);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(SPACE[2], SPACE[1]);
                ui.label(RichText::new("Name").size(SMALL).color(t.muted));
                ui.add(egui::TextEdit::singleline(&mut r.name).char_limit(80).desired_width(200.0));
                ui.label(RichText::new("Project").size(SMALL).color(t.muted));
                ui.add(egui::TextEdit::singleline(&mut r.project).char_limit(60).desired_width(160.0).hint_text("None"));
                if button(ui, Btn::Primary, None, "Save").clicked() { acts.push(Act::Rename); }
                if button(ui, Btn::Ghost, None, "Cancel").clicked() { acts.push(Act::CancelRename); }
            });
        }
        if let Some(f) = p.forgetting.as_mut().filter(|f| f.id == tp.id) { ui.add_space(SPACE[2]); forget_box(f, &tp.name, ui, acts); }
    });
}

fn forget_box(f: &mut Forget, name: &str, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = theme(ui);
    Frame::new().fill(t.surface2).stroke(Stroke::new(1.0_f32, t.danger)).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let Some(pv) = f.preview.clone() else { muted(ui, "Checking what would be forgotten."); return };
        ui.label(RichText::new(model::preview_line(name, &pv, f.all)).size(BODY).color(t.text));
        for s in &pv.samples { muted(ui, &format!("\"{}\"", s)); }
        ui.add_space(SPACE[1]);
        let mut all = f.all;
        ui.radio_value(&mut all, false, "Keep the note, forget the chat messages");
        ui.radio_value(&mut all, true, "Forget everything, the note included");
        if all != f.all { acts.push(Act::AskForget(f.id.clone(), all)); }
        if pv.pictures > 0 { ui.checkbox(&mut f.pictures, format!("Also forget the {} made only for this topic", model::plural(pv.pictures as u64, "picture"))); }
        if all && !pv.memory.is_empty() {
            muted(ui, "Lines that leave memory:");
            for l in pv.memory.iter().take(6) { muted(ui, &format!("•  {}", l)); }
        }
        ui.add_space(SPACE[1]);
        ui.horizontal(|ui| {
            if button(ui, Btn::Danger, None, "Forget").clicked() { acts.push(Act::Forget); }
            if button(ui, Btn::Ghost, None, "Cancel").clicked() { acts.push(Act::CancelForget); }
        });
    });
}

fn came_up(p: &ProjectsPage, tp: &Topic, ui: &mut Ui, now: u64, acts: &mut Vec<Act>) {
    let t = theme(ui);
    card(ui, |ui| {
        ui.label(strong("Where it came up", BODY).color(t.text));
        ui.add_space(SPACE[1]);
        match p.msgs.get(&tp.id) {
            None | Some(None) => muted(ui, "Loading messages."),
            Some(Some(list)) if list.is_empty() => muted(ui, "No chat messages left. The chats were tidied away or forgotten; the note stays."),
            Some(Some(list)) => {
                let others: Vec<&Topic> = p.topics.iter().filter(|x| x.id != tp.id).collect();
                for (i, m) in list.iter().enumerate() {
                    if i > 0 { ui.add_space(SPACE[1]); lightsmith_ui::widgets::divider(ui); ui.add_space(SPACE[1]); }
                    let who = if m.yours { "You" } else { "Assistant" };
                    let when = model::ago(now, m.at);
                    let mut line = who.to_string();
                    if !when.is_empty() { line.push_str(&format!(" · {}", when)); }
                    if !m.chat.is_empty() { line.push_str(&format!(" · in \"{}\"", m.chat)); }
                    muted(ui, &line);
                    ui.label(RichText::new(&m.text).size(BODY).color(t.text));
                    ui.horizontal(|ui| {
                        if !m.session.is_empty() && button(ui, Btn::Ghost, Some("talk"), "Open chat").clicked() { acts.push(Act::OpenChat(m.session.clone())); }
                        if !others.is_empty() && !m.msg_id.is_empty() {
                            egui::ComboBox::from_id_salt(("move", &m.session, &m.msg_id)).selected_text("Move to topic").width(180.0).show_ui(ui, |ui| {
                                for o in &others { if ui.selectable_label(false, o.full_name()).clicked() { acts.push(Act::Move(m.clone(), o.id.clone())); } }
                            });
                        }
                    });
                }
            }
        }
    });
}

// ---------- Chats ----------

fn chats(p: &mut ProjectsPage, ui: &mut Ui, now: u64, acts: &mut Vec<Act>) {
    let t = theme(ui);
    if !p.chats_loaded { muted(ui, "Loading chats."); return; }
    ScrollArea::vertical().id_salt("chats-scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if p.chats.is_empty() { muted(ui, "No saved chats yet. Chats are listed here once they have a message."); }
        for c in &p.chats {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    let right = 170.0;
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - right).max(160.0));
                        ui.horizontal(|ui| {
                            if c.pinned { ui.label(RichText::new("Pinned").size(CAPTION).color(t.accent)); }
                            ui.add(egui::Label::new(strong(&c.title, BODY).color(t.text)).truncate());
                        });
                        muted(ui, &model::chat_meta(c, now));
                        if !c.summary.trim().is_empty() {
                            let s: String = c.summary.trim().chars().take(240).collect();
                            ui.add(egui::Label::new(RichText::new(s).size(SMALL).color(t.muted)).wrap());
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, Btn::Secondary, None, "Open").clicked() { acts.push(Act::OpenChat(c.id.clone())); }
                        let (word, hint) = if c.pinned { ("Unpin", "Housekeeping may tidy it away again") } else { ("Pin", "Keeps it at the top; housekeeping never tidies a pinned chat") };
                        if button(ui, Btn::Ghost, None, word).on_hover_text(hint).clicked() { acts.push(Act::PinChat(c.id.clone(), !c.pinned)); }
                    });
                });
            });
            ui.add_space(SPACE[1]);
        }
        if !p.tidied.is_empty() {
            heading(ui, "Tidied away");
            muted(ui, "These chats went to the Recycle Bin. Their summaries stay here and in search.");
            ui.add_space(SPACE[1]);
            for s in &p.tidied {
                card(ui, |ui| {
                    ui.label(strong(&s.title, BODY).color(t.text));
                    let when = model::ago(now, s.to);
                    if !when.is_empty() { muted(ui, &format!("Last used {}", when.to_lowercase())); }
                    if !s.summary.is_empty() { ui.add(egui::Label::new(RichText::new(&s.summary).size(SMALL).color(t.text)).wrap()); }
                });
                ui.add_space(SPACE[1]);
            }
        }
    });
}

// ---------- Search ----------

fn results(p: &mut ProjectsPage, ui: &mut Ui, now: u64, acts: &mut Vec<Act>) {
    let t = theme(ui);
    if p.hits.is_empty() {
        muted(ui, if p.searching { "Searching." } else { "Nothing matches. Search looks at every word you type, in chats, summaries, topics and notes." });
        return;
    }
    muted(ui, &model::plural(p.hits.len() as u64, "result"));
    ui.add_space(SPACE[1]);
    ScrollArea::vertical().id_salt("search-scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for h in &p.hits {
            let opens = h.opens();
            let body = |ui: &mut Ui| {
                ui.horizontal(|ui| {
                    tag(ui, h.kind.label());
                    ui.add(egui::Label::new(strong(&h.title, BODY).color(t.text)).truncate().selectable(false));
                    let mut by = h.who.clone();
                    let when = model::ago(now, h.at);
                    if !when.is_empty() && h.kind != HitKind::Topic { by = if by.is_empty() { when } else { format!("{} · {}", by, when) }; }
                    if !by.is_empty() { ui.label(RichText::new(by).size(CAPTION).color(t.muted)); }
                });
                if !h.snippet.is_empty() { ui.add(egui::Label::new(RichText::new(&h.snippet).size(SMALL).color(t.muted)).wrap().selectable(false)); }
            };
            if opens.is_some() {
                let r = list_row(ui, false, body);
                let hint = if matches!(opens, Some(model::Open::Chat(_))) { "Open this chat" } else { "Show this topic" };
                if r.on_hover_text(hint).clicked() { acts.push(Act::OpenHit(h.clone())); }
            } else {
                Frame::new().inner_margin(Margin::symmetric(SPACE[2] as i8, SPACE[1] as i8)).show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); });
            }
            ui.add_space(SPACE[0]);
        }
    });
}
