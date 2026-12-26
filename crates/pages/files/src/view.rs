//! Drawing the Files page. Built from the shared components (lightsmith_ui::widgets) plus three small pieces of its
//! own: the filter pill, the file row and the picture card.
use crate::model::{self, MadeKind, REF_KINDS};
use crate::pics::{enc, PREVIEW, THUMB};
use crate::{FilesPage, Load, Tab};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Color32, CornerRadius, FontId, Layout, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2};
use lightsmith_shell::Ctx;
use lightsmith_ui::icons::icon;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, Kind, Status};
use std::sync::Arc;

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Width of the preview and detail pane.
const PANE: f32 = 340.0;
/// Height of one made-file row.
const ROW: f32 = 56.0;
/// A picture card on the shelf.
const CARD: Vec2 = Vec2::new(156.0, 156.0);
const CARD_PIC: f32 = 112.0;

pub fn show(p: &mut FilesPage, ui: &mut Ui, cx: &mut Ctx, wake: Wake) {
    let t = widgets::theme(ui);
    ui.horizontal(|ui| {
        ui.label(widgets::strong("Files", TITLE).color(t.text));
        ui.add_space(SPACE[3]);
        for (tab, label) in [(Tab::Made, "Made files"), (Tab::Refs, "References"), (Tab::Computer, "This computer")] {
            if pill(ui, label, p.tab == tab).clicked() && p.tab != tab { p.tab = tab; p.notice = None; }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, Kind::Ghost, None, "Refresh").clicked() { p.reload(cx); }
            let loading = match p.tab { Tab::Made => p.made_load == Load::Loading, Tab::Refs => p.refs_load == Load::Loading, Tab::Computer => p.found_load == Load::Loading };
            if p.busy > 0 { badge(ui, Status::Busy, "Saving"); } else if loading { badge(ui, Status::Busy, "Loading"); }
        });
    });
    ui.add_space(SPACE[2]);
    match p.tab { Tab::Made => made(p, ui, cx, wake), Tab::Refs => refs(p, ui, cx, wake), Tab::Computer => computer(p, ui, cx) }
}

// ---------- This computer ----------

/// Height of one result row.
const FOUND_ROW: f32 = 48.0;

fn computer(p: &mut FilesPage, ui: &mut Ui, cx: &mut Ctx) {
    let t = widgets::theme(ui);
    let before = p.find_query.clone();
    ui.horizontal(|ui| {
        ui.allocate_ui(Vec2::new(360.0, 32.0), |ui| widgets::search(ui, &mut p.find_query, "Find files and folders by name"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if p.found_load == Load::Ready && !p.find_query.trim().is_empty() {
                let n = p.found.len();
                ui.label(RichText::new(format!("{} {}", n, if n == 1 { "match" } else { "matches" })).size(SMALL).color(t.muted));
            }
        });
    });
    if p.find_query != before { p.find_typed = Some(std::time::Instant::now()); }
    p.find_tick(std::time::Instant::now(), cx);
    if p.find_pending() { ui.ctx().request_repaint_after(crate::FIND_PAUSE); }
    if let Some(st) = &p.index { ui.label(RichText::new(st.line(now_ms())).size(CAPTION).color(t.muted)); }
    ui.add_space(SPACE[2]);
    notice(p, ui);

    if let Load::Failed(e) = p.found_load.clone() {
        if empty(ui, "warning", "File search isn't available", &e, Some("Try again")) { p.find_asked = None; }
        return;
    }
    if p.index.as_ref().is_some_and(|s| !s.on) {
        empty(ui, "research", "Instant file search is off", "Switch it on in Settings, Tools to find files and folders by name as you type.", None);
        return;
    }
    if p.find_query.trim().is_empty() {
        empty(ui, "research", "Find anything on this computer", "Type part of a name. Typos and missing letters are fine; *.pdf finds every PDF.", None);
        return;
    }
    if p.found.is_empty() {
        if p.found_load == Load::Ready { empty(ui, "research", "No matches", "Try other words, or fewer of them.", None); }
        return;
    }

    let has_pane = p.selected_found().is_some();
    let avail = ui.available_size();
    ui.horizontal_top(|ui| {
        let list_w = if has_pane { (avail.x - PANE - SPACE[3]).max(240.0) } else { avail.x };
        ui.allocate_ui_with_layout(Vec2::new(list_w, avail.y), Layout::top_down(Align::Min), |ui| {
            ui.set_width(list_w);
            let mut pick = None;
            ScrollArea::vertical().id_salt("files-found").auto_shrink([false, false]).show_rows(ui, FOUND_ROW, p.found.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for i in range {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), FOUND_ROW), Sense::click());
                    let f = &p.found[i];
                    if ui.is_rect_visible(rect) {
                        let selected = p.found_sel.as_deref() == Some(f.path.as_str());
                        let fill = if selected { t.surface2 } else if resp.hovered() { t.surface } else { Color32::TRANSPARENT };
                        let body = rect.shrink2(Vec2::new(0.0, 2.0));
                        ui.painter().rect_filled(body, CornerRadius::same(RADIUS_CONTROL), fill);
                        let ic = Rect::from_min_size(egui::pos2(body.left() + SPACE[1], body.center().y - 16.0), Vec2::splat(32.0));
                        icon_box(ui, ic, if f.folder { "folder" } else { "file" });
                        let x = ic.right() + SPACE[2];
                        let w = body.right() - x - SPACE[2];
                        ui.painter().galley(egui::pos2(x, body.top() + 6.0), one_line(ui, &f.name, BODY, t.text, w), t.text);
                        let sub = format!("{}  ·  {}", f.folder_of(), f.detail(now_ms()));
                        ui.painter().galley(egui::pos2(x, body.top() + 25.0), one_line(ui, &sub, CAPTION, t.muted, w), t.muted);
                    }
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.double_clicked() { pick = Some((f.path.clone(), true)); } else if resp.clicked() { pick = Some((f.path.clone(), false)); }
                }
            });
            if let Some((path, open)) = pick {
                p.found_sel = Some(path);
                p.notice = None;
                if open { p.open_found(false); }
            }
        });
        if has_pane {
            ui.add_space(SPACE[3]);
            ui.allocate_ui_with_layout(Vec2::new(PANE, avail.y), Layout::top_down(Align::Min), |ui| {
                ui.set_width(PANE);
                found_pane(p, ui);
            });
        }
    });
}

fn found_pane(p: &mut FilesPage, ui: &mut Ui) {
    let t = widgets::theme(ui);
    let Some(f) = p.selected_found().cloned() else { return };
    card(ui, |ui| {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 96.0), Sense::hover());
        icon_box(ui, r, if f.folder { "folder" } else { "file" });
        ui.add_space(SPACE[2]);
        ui.add(egui::Label::new(widgets::strong(&f.name, SUBTITLE).color(t.text)).wrap());
        ui.add_space(SPACE[1]);
        let mut rows: Vec<(&str, String)> = vec![("Type", if f.folder { "Folder".into() } else { "File".into() })];
        if !f.folder { rows.push(("Size", model::size(f.bytes))); }
        let when = model::ago(now_ms(), f.changed);
        if !when.is_empty() { rows.push(("Changed", when)); }
        egui::Grid::new("files-found-info").num_columns(2).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
            for (k, v) in rows {
                ui.label(RichText::new(k).size(SMALL).color(t.muted));
                ui.label(RichText::new(v).size(SMALL).color(t.text));
                ui.end_row();
            }
        });
        ui.add_space(SPACE[1]);
        ui.label(RichText::new("Location").size(SMALL).color(t.muted));
        ui.add(egui::Label::new(RichText::new(&f.path).size(CAPTION).monospace().color(t.text)).wrap());
        ui.add_space(SPACE[2]);
        ui.horizontal_wrapped(|ui| {
            let can = f.can_open();
            let open = ui.add_enabled_ui(can, |ui| button(ui, Kind::Primary, None, "Open")).inner;
            let open = if can { open } else { open.on_disabled_hover_text("Programs and scripts aren't started from a search. Use Show in folder instead.") };
            if open.clicked() { p.open_found(false); }
            if button(ui, Kind::Secondary, Some("folder"), "Show in folder").clicked() { p.open_found(true); }
            if button(ui, Kind::Ghost, None, "Copy path").clicked() {
                ui.ctx().copy_text(f.path.clone());
                p.notice = Some(crate::Notice { ok: true, text: "Path copied.".into() });
            }
        });
    });
}

// ---------- Shared pieces ----------

/// A filter or tab pill: filled when selected.
fn pill(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let t = widgets::theme(ui);
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(SMALL), if on { t.text } else { t.muted });
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + SPACE[2] * 2.0, 26.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if on { t.surface2 } else if resp.hovered() { t.surface } else { Color32::TRANSPARENT };
        let stroke = if on { Stroke::new(1.0_f32, t.border) } else { Stroke::NONE };
        ui.painter().rect(rect, CornerRadius::same(255), fill, stroke, StrokeKind::Inside);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, t.text);
        if resp.has_focus() { ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same(255), Stroke::new(2.0_f32, t.accent), StrokeKind::Outside); }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Text cut to one line with an ellipsis.
fn one_line(ui: &Ui, text: &str, size: f32, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = LayoutJob::simple(text.to_string(), FontId::proportional(size), color, width);
    job.wrap = TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// A bordered panel.
fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = widgets::theme(ui);
    egui::Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(egui::Margin::same(SPACE[3] as i8)).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

/// The empty or failed state of a list: a title, one sentence, and an optional action.
fn empty(ui: &mut Ui, icon_name: &str, title: &str, lead: &str, action: Option<&str>) -> bool {
    let t = widgets::theme(ui);
    let mut pressed = false;
    card(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(SPACE[4]);
            if let Some(img) = icon(ui.ctx(), icon_name, 32.0, t.muted) { ui.add(img); }
            ui.add_space(SPACE[1]);
            ui.label(widgets::strong(title, SUBTITLE).color(t.text));
            ui.label(RichText::new(lead).size(SMALL).color(t.muted));
            if let Some(a) = action { ui.add_space(SPACE[2]); pressed = button(ui, Kind::Secondary, None, a).clicked(); }
            ui.add_space(SPACE[4]);
        });
    });
    pressed
}

/// The outcome of the last action: a coloured dot plus its words.
fn notice(p: &FilesPage, ui: &mut Ui) {
    let Some(n) = &p.notice else { return };
    let t = widgets::theme(ui);
    ui.horizontal_wrapped(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.5, if n.ok { t.success } else { t.danger });
        ui.label(RichText::new(&n.text).size(SMALL).color(t.text));
    });
    ui.add_space(SPACE[1]);
}

/// Draws `tex` filling `rect` (cropped to keep its shape) or fitted inside it.
fn paint_pic(ui: &Ui, tex: &TextureHandle, rect: Rect, cover: bool, rounding: u8) -> Rect {
    let [w, h] = tex.size();
    let (tw, th) = (w.max(1) as f32, h.max(1) as f32);
    let (ar_t, ar_r) = (tw / th, rect.width() / rect.height().max(1.0));
    if cover {
        let uv = if ar_t > ar_r { let k = (1.0 - ar_r / ar_t) / 2.0; Rect::from_min_max(egui::pos2(k, 0.0), egui::pos2(1.0 - k, 1.0)) }
            else { let k = (1.0 - ar_t / ar_r) / 2.0; Rect::from_min_max(egui::pos2(0.0, k), egui::pos2(1.0, 1.0 - k)) };
        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), rect.size())).uv(uv).corner_radius(CornerRadius::same(rounding)).paint_at(ui, rect);
        rect
    } else {
        let s = (rect.width() / tw).min(rect.height() / th);
        let r = Rect::from_center_size(rect.center(), Vec2::new(tw * s, th * s));
        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), r.size())).corner_radius(CornerRadius::same(rounding)).paint_at(ui, r);
        r
    }
}

/// A box with the kind's line icon in it, for files without a picture.
fn icon_box(ui: &Ui, rect: Rect, icon_name: &str) {
    let t = widgets::theme(ui);
    ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), t.surface2);
    let s = (rect.height() * 0.45).clamp(ICON_SMALL, 40.0);
    if let Some(img) = icon(ui.ctx(), icon_name, s, t.muted) { img.paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(s))); }
}

fn kind_icon(kind: &str) -> &'static str {
    match kind { "image" => "image", "video" => "video", "audio" => "speaker", "document" => "document", "model" => "cube", "folder" => "folder", _ => "file" }
}

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

// ---------- Made files ----------

fn made(p: &mut FilesPage, ui: &mut Ui, cx: &mut Ctx, wake: Wake) {
    let t = widgets::theme(ui);
    let shown = model::shown_made(&p.made, p.made_kind, &p.made_search);
    ui.horizontal(|ui| {
        ui.allocate_ui(Vec2::new(240.0, 32.0), |ui| widgets::search(ui, &mut p.made_search, "Search files"));
        ui.add_space(SPACE[1]);
        for k in MadeKind::ALL {
            // The two Blender kinds show only once there is a model of one.
            if matches!(k, MadeKind::Blend | MadeKind::Mesh) && p.made_kind != k && !p.made.iter().any(|m| k.takes(m)) { continue; }
            if pill(ui, k.label(), p.made_kind == k).clicked() { p.made_kind = k; } }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if p.made_load == Load::Ready {
                let n = shown.len();
                ui.label(RichText::new(format!("{} {}", n, if n == 1 { "file" } else { "files" })).size(SMALL).color(t.muted));
            }
        });
    });
    ui.add_space(SPACE[2]);
    notice(p, ui);

    if p.made.is_empty() {
        match p.made_load.clone() {
            Load::Failed(e) => { if empty(ui, "warning", "Files couldn't be loaded", &e, Some("Try again")) { p.load_made(cx); } }
            Load::Ready => { empty(ui, "folder", "No files yet", "Files created in chat, such as images, documents, audio and 3D models, appear here.", None); }
            _ => { ui.label(RichText::new("Loading files").size(SMALL).color(t.muted)); }
        }
        return;
    }
    if shown.is_empty() {
        empty(ui, "research", "No matching files", "Try other words or another file type.", None);
        return;
    }

    let has_pane = p.selected_made().is_some();
    let avail = ui.available_size();
    ui.horizontal_top(|ui| {
        let list_w = if has_pane { (avail.x - PANE - SPACE[3]).max(240.0) } else { avail.x };
        ui.allocate_ui_with_layout(Vec2::new(list_w, avail.y), Layout::top_down(Align::Min), |ui| {
            ui.set_width(list_w);
            let mut pick = None;
            ScrollArea::vertical().id_salt("files-made").auto_shrink([false, false]).show_rows(ui, ROW, shown.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for &i in &shown[range] { if made_row(p, ui, i, &wake) { pick = Some(p.made[i].path.clone()); } }
            });
            if let Some(path) = pick { p.select_made(&path, cx); }
        });
        if has_pane {
            ui.add_space(SPACE[3]);
            ui.allocate_ui_with_layout(Vec2::new(PANE, avail.y), Layout::top_down(Align::Min), |ui| {
                ui.set_width(PANE);
                ScrollArea::vertical().id_salt("files-made-pane").auto_shrink([false, false]).show(ui, |ui| made_pane(p, ui, &wake));
            });
        }
    });
}

/// One file in the list. Returns true when it was clicked.
fn made_row(p: &mut FilesPage, ui: &mut Ui, i: usize, wake: &Wake) -> bool {
    let t = widgets::theme(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), Sense::click());
    if !ui.is_rect_visible(rect) { return resp.clicked(); }
    let m = &p.made[i];
    let selected = p.made_sel.as_deref() == Some(m.path.as_str());
    let fill = if selected { t.surface2 } else if resp.hovered() { t.surface } else { Color32::TRANSPARENT };
    let body = rect.shrink2(Vec2::new(0.0, 2.0));
    ui.painter().rect_filled(body, CornerRadius::same(RADIUS_CONTROL), fill);
    let pic = Rect::from_min_size(egui::pos2(body.left() + SPACE[1], body.center().y - 20.0), Vec2::splat(40.0));
    let tex = if m.has_thumb() {
        let (path, image) = (m.path.clone(), m.kind == "image");
        p.pics.as_mut().and_then(|x| x.get(&format!("thumb:{}", path), || {
            let mut u = vec![format!("/api/thumb?path={}", enc(&path))];
            if image { u.push(format!("/api/file?path={}", enc(&path))); }
            u
        }, THUMB, || wake.clone()).cloned())
    } else { None };
    let m = &p.made[i];
    match tex { Some(tx) => { paint_pic(ui, &tx, pic, true, RADIUS_CONTROL); } None => icon_box(ui, pic, kind_icon(&m.kind)) }
    let x = pic.right() + SPACE[2];
    let w = body.right() - x - SPACE[2];
    let name = one_line(ui, m.display(), BODY, t.text, w);
    let detail = one_line(ui, &m.detail(now_ms()), SMALL, t.muted, w);
    ui.painter().galley(egui::pos2(x, body.top() + 9.0), name, t.text);
    ui.painter().galley(egui::pos2(x, body.top() + 29.0), detail, t.muted);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn made_pane(p: &mut FilesPage, ui: &mut Ui, wake: &Wake) {
    let t = widgets::theme(ui);
    let Some(m) = p.selected_made().cloned() else { return };
    card(ui, |ui| {
        let w = ui.available_width();
        // The preview: the picture, the start of a text file, or the kind's icon.
        match m.kind.as_str() {
            "image" | "video" => {
                let (path, image) = (m.path.clone(), m.kind == "image");
                let key = format!("{}:{}", if image { "full" } else { "thumb" }, path);
                let tex = p.pics.as_mut().and_then(|x| x.get(&key, || {
                    if image { vec![format!("/api/file?path={}", enc(&path))] } else { vec![format!("/api/thumb?path={}", enc(&path))] }
                }, if image { PREVIEW } else { THUMB }, || wake.clone()).cloned());
                let failed = p.pics.as_ref().is_some_and(|x| x.failed(&key));
                let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 220.0), Sense::hover());
                match tex {
                    Some(tx) => { ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), t.surface2); paint_pic(ui, &tx, rect.shrink(SPACE[0]), false, RADIUS_CONTROL); }
                    None => {
                        icon_box(ui, rect, kind_icon(&m.kind));
                        if !failed { ui.painter().text(rect.center_bottom() - Vec2::new(0.0, SPACE[2]), egui::Align2::CENTER_BOTTOM, "Loading preview", FontId::proportional(CAPTION), t.muted); }
                    }
                }
            }
            "document" => {
                match p.peek.as_ref().filter(|x| x.0 == m.path).map(|x| &x.1) {
                    Some(Ok(pk)) => {
                        egui::Frame::new().fill(t.surface2).corner_radius(CornerRadius::same(RADIUS_CONTROL)).inner_margin(egui::Margin::same(SPACE[1] as i8)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::both().id_salt("files-peek").max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                                ui.label(RichText::new(&pk.text).monospace().size(CAPTION).color(t.text));
                            });
                        });
                        if pk.cut { ui.label(RichText::new("Showing the start of the file.").size(CAPTION).color(t.muted)); }
                    }
                    Some(Err(e)) => { let (r, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover()); icon_box(ui, r, "document"); ui.label(RichText::new(e).size(SMALL).color(t.muted)); }
                    None => { let (r, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover()); icon_box(ui, r, "document"); }
                }
            }
            k => {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
                icon_box(ui, r, kind_icon(k));
                ui.label(RichText::new("No preview is available for this file type.").size(SMALL).color(t.muted));
            }
        }
        ui.add_space(SPACE[2]);
        ui.add(egui::Label::new(widgets::strong(m.display(), SUBTITLE).color(t.text)).wrap());
        if !m.title.is_empty() { ui.label(RichText::new(&m.name).size(SMALL).color(t.muted)); }
        ui.add_space(SPACE[1]);
        let mut rows: Vec<(&str, String)> = vec![("Type", m.kind_name().to_string())];
        if m.kind != "folder" { rows.push(("Size", model::size(m.bytes))); }
        let when = model::ago(now_ms(), m.at);
        if !when.is_empty() { rows.push(("Created", when)); }
        let tool = model::tool_label(&m.tool);
        if !tool.is_empty() { rows.push(("Made with", tool.to_string())); }
        egui::Grid::new("files-made-info").num_columns(2).spacing([SPACE[2], SPACE[0]]).show(ui, |ui| {
            for (k, v) in rows {
                ui.label(RichText::new(k).size(SMALL).color(t.muted));
                ui.label(RichText::new(v).size(SMALL).color(t.text));
                ui.end_row();
            }
        });
        ui.add_space(SPACE[1]);
        ui.label(RichText::new("Location").size(SMALL).color(t.muted));
        ui.add(egui::Label::new(RichText::new(&m.path).size(CAPTION).monospace().color(t.text)).wrap());
        ui.add_space(SPACE[2]);
        ui.horizontal_wrapped(|ui| {
            let open = ui.add_enabled_ui(m.can_open, |ui| button(ui, Kind::Primary, None, "Open")).inner;
            let open = if m.can_open { open } else { open.on_disabled_hover_text("This file type isn't opened from Lightsmith. Use Show in folder instead.") };
            if open.clicked() { p.open_made(false); }
            if button(ui, Kind::Secondary, Some("folder"), "Show in folder").clicked() { p.open_made(true); }
            if button(ui, Kind::Ghost, None, "Copy path").clicked() {
                ui.ctx().copy_text(m.path.clone());
                p.notice = Some(crate::Notice { ok: true, text: "Path copied.".into() });
            }
        });
    });
}

// ---------- References ----------

fn refs(p: &mut FilesPage, ui: &mut Ui, cx: &mut Ctx, wake: Wake) {
    let t = widgets::theme(ui);
    ui.horizontal(|ui| {
        ui.allocate_ui(Vec2::new(240.0, 32.0), |ui| widgets::search(ui, &mut p.ref_search, "Search references"));
        ui.add_space(SPACE[1]);
        if pill(ui, "All", p.ref_kind.is_none()).clicked() { p.ref_kind = None; }
        for (k, label) in REF_KINDS { if pill(ui, label, p.ref_kind == Some(k)).clicked() { p.ref_kind = Some(k); } }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, Kind::Primary, Some("image"), "Add pictures").clicked() {
                if let Some(files) = lightsmith_ui::dialog::file().set_title("Add pictures to References").add_filter("Pictures", &["png", "jpg", "jpeg", "webp"]).pick_files() {
                    p.take_files(files);
                }
            }
        });
    });
    ui.add_space(SPACE[2]);
    notice(p, ui);
    if !p.to_add.is_empty() { add_card(p, ui, cx); ui.add_space(SPACE[2]); }

    let shown = model::shown_refs(&p.refs, p.ref_kind, &p.ref_search);
    if p.refs.is_empty() {
        match p.refs_load.clone() {
            Load::Failed(e) => { if empty(ui, "warning", "References couldn't be loaded", &e, Some("Try again")) { p.load_refs(cx); } }
            Load::Ready => { empty(ui, "image", "No references yet", "Add pictures of characters, scenes, styles and objects to use when generating images and video. You can also drop pictures here.", None); }
            _ => { ui.label(RichText::new("Loading references").size(SMALL).color(t.muted)); }
        }
        return;
    }
    if shown.is_empty() {
        empty(ui, "research", "No matching references", "Try other words or another kind.", None);
        return;
    }

    let has_pane = p.selected_ref().is_some();
    let avail = ui.available_size();
    ui.horizontal_top(|ui| {
        let grid_w = if has_pane { (avail.x - PANE - SPACE[3]).max(CARD.x) } else { avail.x };
        ui.allocate_ui_with_layout(Vec2::new(grid_w, avail.y), Layout::top_down(Align::Min), |ui| {
            ui.set_width(grid_w);
            let mut pick = None;
            ScrollArea::vertical().id_salt("files-refs").auto_shrink([false, false]).show(ui, |ui| {
                let groups = model::grouped(&p.refs, &shown);
                let cols = (((grid_w - SPACE[3]) + SPACE[2]) / (CARD.x + SPACE[2])).floor().max(1.0) as usize;
                for (label, idx) in groups {
                    if p.ref_kind.is_none() { widgets::heading(ui, &format!("{} ({})", label, idx.len())); }
                    for row in idx.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = SPACE[2];
                            for &i in row { if ref_card(p, ui, i, &wake) { pick = Some(p.refs[i].id.clone()); } }
                        });
                        ui.add_space(SPACE[2]);
                    }
                }
            });
            if let Some(id) = pick { p.select_ref(&id); }
        });
        if has_pane {
            ui.add_space(SPACE[3]);
            ui.allocate_ui_with_layout(Vec2::new(PANE, avail.y), Layout::top_down(Align::Min), |ui| {
                ui.set_width(PANE);
                ScrollArea::vertical().id_salt("files-refs-pane").auto_shrink([false, false]).show(ui, |ui| ref_pane(p, ui, cx, &wake));
            });
        }
    });
}

/// The pictures waiting to be added: their names, one kind for all of them, and Add.
fn add_card(p: &mut FilesPage, ui: &mut Ui, cx: &mut Ctx) {
    let t = widgets::theme(ui);
    let n = p.to_add.len();
    card(ui, |ui| {
        ui.label(widgets::strong(&format!("{} {} ready to add", n, if n == 1 { "picture" } else { "pictures" }), BODY).color(t.text));
        let names: Vec<&str> = p.to_add.iter().map(|x| x.0.as_str()).collect();
        ui.add(egui::Label::new(RichText::new(names.join(", ")).size(SMALL).color(t.muted)).wrap());
        ui.add_space(SPACE[1]);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Kind").size(SMALL).color(t.muted));
            kind_combo(ui, "files-add-kind", &mut p.add_kind);
            ui.add_space(SPACE[2]);
            let label = if n == 1 { "Add picture".to_string() } else { format!("Add {} pictures", n) };
            if button(ui, Kind::Primary, None, &label).clicked() { p.add_pictures(cx); }
            if button(ui, Kind::Ghost, None, "Cancel").clicked() { p.to_add.clear(); }
        });
    });
}

fn kind_combo(ui: &mut Ui, id: &str, kind: &mut &'static str) {
    egui::ComboBox::from_id_salt(id).selected_text(model::ref_kind_label(kind)).show_ui(ui, |ui| {
        for (k, _) in REF_KINDS { ui.selectable_value(kind, k, model::ref_kind_label(k)); }
    });
}

/// One picture on the shelf. Returns true when it was clicked.
fn ref_card(p: &mut FilesPage, ui: &mut Ui, i: usize, wake: &Wake) -> bool {
    let t = widgets::theme(ui);
    let (rect, resp) = ui.allocate_exact_size(CARD, Sense::click());
    if !ui.is_rect_visible(rect) { return resp.clicked(); }
    let r = &p.refs[i];
    let selected = p.edit.as_ref().is_some_and(|e| e.id == r.id);
    let stroke = if selected { Stroke::new(2.0_f32, t.accent) } else { Stroke::new(1.0_f32, t.border) };
    ui.painter().rect(rect, CornerRadius::same(RADIUS_PANEL), if resp.hovered() { t.surface2 } else { t.surface }, stroke, StrokeKind::Inside);
    let pic = Rect::from_min_size(rect.min + Vec2::splat(SPACE[0] + 2.0), Vec2::new(CARD.x - 12.0, CARD_PIC));
    let (key, url) = (format!("ref:{}:{}:t", r.id, r.url), r.url.clone());
    let tex = p.pics.as_mut().and_then(|x| x.get(&key, || vec![url], THUMB, || wake.clone()).cloned());
    let r = &p.refs[i];
    match tex { Some(tx) => { paint_pic(ui, &tx, pic, true, RADIUS_CONTROL); } None => icon_box(ui, pic, "image") }
    let w = CARD.x - SPACE[2] * 2.0;
    ui.painter().galley(egui::pos2(rect.left() + SPACE[2], pic.bottom() + 6.0), one_line(ui, &r.name, SMALL, t.text, w), t.text);
    ui.painter().galley(egui::pos2(rect.left() + SPACE[2], pic.bottom() + 23.0), one_line(ui, model::ref_kind_label(&r.kind), CAPTION, t.muted, w), t.muted);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn ref_pane(p: &mut FilesPage, ui: &mut Ui, cx: &mut Ctx, wake: &Wake) {
    let t = widgets::theme(ui);
    let Some(r) = p.selected_ref().cloned() else { return };
    card(ui, |ui| {
        let w = ui.available_width();
        let (key, url) = (format!("ref:{}:{}:b", r.id, r.url), r.url.clone());
        let tex = p.pics.as_mut().and_then(|x| x.get(&key, || vec![url], PREVIEW, || wake.clone()).cloned());
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 240.0), Sense::hover());
        match tex {
            Some(tx) => { ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), t.surface2); paint_pic(ui, &tx, rect.shrink(SPACE[0]), false, RADIUS_CONTROL); }
            None => icon_box(ui, rect, "image"),
        }
        let detail = r.detail();
        if !detail.is_empty() { ui.label(RichText::new(detail).size(CAPTION).color(t.muted)); }
        ui.add_space(SPACE[2]);
        let Some(e) = p.edit.as_mut() else { return };
        ui.label(RichText::new("Name").size(SMALL).color(t.muted));
        ui.add(egui::TextEdit::singleline(&mut e.name).char_limit(60).desired_width(f32::INFINITY));
        ui.add_space(SPACE[1]);
        ui.label(RichText::new("Kind").size(SMALL).color(t.muted));
        let mut k: &'static str = REF_KINDS.iter().find(|x| x.0 == e.kind).map(|x| x.0).unwrap_or("chat");
        kind_combo(ui, "files-ref-kind", &mut k);
        e.kind = k.to_string();
        ui.add_space(SPACE[1]);
        ui.label(RichText::new("Notes").size(SMALL).color(t.muted));
        ui.add(egui::TextEdit::multiline(&mut e.notes).char_limit(300).desired_rows(3).desired_width(f32::INFINITY).hint_text("Details to keep when generating, such as clothing or colours"));
        if !r.seen.is_empty() {
            ui.add_space(SPACE[1]);
            ui.label(RichText::new("Image description").size(SMALL).color(t.muted));
            ui.add(egui::Label::new(RichText::new(&r.seen).size(SMALL).color(t.text)).wrap());
        }
        ui.add_space(SPACE[2]);
        ui.label(RichText::new("Mention the name in chat to generate images or video from this reference.").size(CAPTION).color(t.muted));
        ui.add_space(SPACE[2]);
        let edited = p.edited();
        if p.confirm_remove.as_deref() == Some(r.id.as_str()) {
            ui.add(egui::Label::new(RichText::new(format!("Remove {}? The picture is deleted from the shelf and can't be restored.", r.name)).size(SMALL).color(t.text)).wrap());
            ui.horizontal(|ui| {
                if button(ui, Kind::Danger, None, "Remove picture").clicked() { p.remove_ref(cx); }
                if button(ui, Kind::Ghost, None, "Cancel").clicked() { p.confirm_remove = None; }
            });
        } else {
            ui.horizontal(|ui| {
                if ui.add_enabled_ui(edited && p.busy == 0, |ui| button(ui, Kind::Primary, None, "Save changes")).inner.clicked() { p.save_ref(cx); }
                if edited && button(ui, Kind::Ghost, None, "Discard").clicked() { p.select_ref(&r.id); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Kind::Secondary, None, "Remove").clicked() { p.remove_ref(cx); }
                });
            });
        }
    });
}
