// Find anything (Ctrl+K, Cmd+K on a Mac): one box that reaches every page, Lab tool, setting, chat and Help topic by
// name. The window builds the list each time the box opens (pages from its page list, the rest from each page's
// `finds`), so a page added to the window, or a plugin installed, shows up here with no change to this file.
// The fixed list is never sent to the brain. Files and folders come from Instant file search: as you type (after a
// short pause, two letters or more) the window asks the brain's index (`GET /api/core/find-files`) and the matches go
// under the fixed results, still ranked by the index's fuzzy search. Picking one opens it on this computer.
//
// The ranking follows Bob's find.js (rankFind, MouseWurX/Bob, GPL-3.0): every typed word must appear, then pages come
// before tools, settings, chats and Help, so a few Help titles never push the place you meant off the list.
use crate::tokens::*;
use crate::widgets::search;
use egui::{Align2, CornerRadius, Frame, Id, Key, Margin, Modifiers, RichText, Sense, Stroke, Vec2};
use serde_json::Value;
use std::time::{Duration, Instant};

/// One result: what it is called, what kind of thing it is, the page that opens it and what that page is handed.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    /// "Page", "Tool", "Settings", "Setting", "Chat", "Help", or a kind a page names.
    pub kind: String,
    pub words: String,
    /// The page brought to the front.
    pub page: String,
    /// Handed to that page's `open_found`; empty for the page itself.
    pub key: String,
}

impl Item {
    pub fn page(id: &str, title: &str, words: &str) -> Self {
        Item { label: title.into(), kind: "Page".into(), words: words.into(), page: id.into(), key: String::new() }
    }
}

/// Where a kind ranks: places you go to first, then what is inside them.
fn weight(kind: &str) -> f32 {
    match kind { "Page" => 300.0, "Tool" => 250.0, "Settings" => 220.0, "Setting" => 200.0, "Chat" => 100.0, "Help" => 0.0, _ => 150.0 }
}

/// The results for a query, best first, at most `max`. With nothing typed, the pages in window order.
pub fn rank<'a>(items: &'a [Item], query: &str, max: usize) -> Vec<&'a Item> {
    let q = query.trim().to_lowercase();
    if q.is_empty() { return items.iter().filter(|i| i.kind == "Page").take(max).collect(); }
    let parts: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(f32, usize)> = items.iter().enumerate().filter_map(|(n, i)| {
        let label = i.label.to_lowercase();
        let hay = format!("{} {}", label, i.words.to_lowercase());
        if !parts.iter().all(|p| hay.contains(p)) { return None; }
        let s = 1000.0 + if label.starts_with(&q) { 100.0 } else { 0.0 } + if label.contains(&q) { 50.0 } else { 0.0 }
            + weight(&i.kind) - label.chars().count() as f32 / 100.0;
        Some((s, n))
    }).collect();
    // Stable: equal scores keep the window's order.
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    scored.into_iter().take(max).map(|(_, n)| &items[n]).collect()
}

/// How many results the box shows.
pub const MAX: usize = 12;
/// Files shown under the fixed results: at least this many when there are any, and never more than `FILES_MAX`.
pub const FILES_MIN: usize = 4;
pub const FILES_MAX: usize = 6;
/// How long typing must pause before the file index is asked.
pub const PAUSE: Duration = Duration::from_millis(150);

/// The kinds a file result carries (the page "files" opens nothing for them; the window opens the path itself).
pub const FILE: &str = "File";
pub const FOLDER: &str = "Folder";

/// File results from the brain's answer (`GET /api/core/find-files`): the name as label, the full path as key and
/// words.
pub fn files_from(v: &Value) -> Vec<Item> {
    v.get("results").and_then(Value::as_array).into_iter().flatten().filter_map(|r| {
        let path = r.get("path")?.as_str()?.to_string();
        let name = r.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| path.clone());
        let folder = r.get("folder").and_then(Value::as_bool).unwrap_or(false);
        Some(Item { label: name, kind: if folder { FOLDER } else { FILE }.into(), words: path.clone(), page: String::new(), key: path })
    }).collect()
}

/// Whether a result is a file or folder from the index.
pub fn is_file(item: &Item) -> bool { item.kind == FILE || item.kind == FOLDER }

/// The folder a path is in, for the muted text after a file's name.
fn parent_of(path: &str) -> &str {
    let cut = path.trim_end_matches(['/', '\\']).rfind(['/', '\\']).unwrap_or(0);
    &path[..cut]
}

/// The Find anything box. `open` it with the current list; `show` draws it each frame and hands back the pick.
#[derive(Default)]
pub struct Find {
    pub is_open: bool,
    pub query: String,
    /// The highlighted result.
    pub at: usize,
    pub items: Vec<Item>,
    focus: bool,
    /// Files and folders from the index, for the query in `files_for`.
    pub files: Vec<Item>,
    pub files_for: String,
    /// The last query the index was asked about.
    pub asked: String,
    /// When the query last changed.
    pub typed_at: Option<Instant>,
}

impl Find {
    pub fn open(&mut self, items: Vec<Item>) {
        *self = Find { is_open: true, query: String::new(), at: 0, items, focus: true, ..Default::default() };
    }
    pub fn close(&mut self) { self.is_open = false; self.items.clear(); self.files.clear(); }

    /// The fixed results, then the files from the index (only while something is typed).
    pub fn results(&self) -> Vec<&Item> {
        let mut out = rank(&self.items, &self.query, MAX);
        if !self.query.trim().is_empty() && !self.files.is_empty() {
            let room = MAX.saturating_sub(out.len()).clamp(FILES_MIN, FILES_MAX);
            out.extend(self.files.iter().take(room));
        }
        out
    }

    /// The query to ask the file index about now, if any: two letters or more, not asked yet, typing paused.
    pub fn wants_files(&self, now: Instant) -> Option<String> {
        let q = self.query.trim();
        if !self.is_open || q.chars().count() < 2 || q == self.asked { return None; }
        if self.typed_at.is_some_and(|t| now.duration_since(t) < PAUSE) { return None; }
        Some(q.to_string())
    }

    /// Whether a query is waiting for typing to pause (the window draws again after `PAUSE`).
    pub fn pending(&self) -> bool { self.is_open && self.query.trim().chars().count() >= 2 && self.query.trim() != self.asked }

    /// The index's answer for `q`; kept only if it is still what is typed.
    pub fn set_files(&mut self, q: &str, v: &Value) {
        if q != self.query.trim() { return; }
        self.files = files_from(v);
        self.files_for = q.to_string();
    }

    /// Moves the highlight (Up and Down keys), staying on the list.
    pub fn step(&mut self, by: i32) {
        let n = self.results().len();
        if n == 0 { self.at = 0; return; }
        self.at = (self.at as i32 + by).clamp(0, n as i32 - 1) as usize;
    }

    /// Draws the box while it is open. Returns the result picked (Enter or a click); Esc or a click outside closes it.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Item> {
        if !self.is_open { return None; }
        let t = crate::theme_of(ctx);
        // The keys the list uses, taken before the text field sees them.
        let (down, up, enter) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::Enter)));
        if down { self.step(1); }
        if up { self.step(-1); }
        let mut picked = if enter { self.results().get(self.at).map(|i| (*i).clone()) } else { None };
        let area = egui::Modal::default_area(Id::new("find-anything")).anchor(Align2::CENTER_TOP, Vec2::new(0.0, 96.0));
        let frame = Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(CornerRadius::same(RADIUS_PANEL))
            .inner_margin(Margin::same(SPACE[3] as i8));
        let before = self.query.clone();
        let resp = egui::Modal::new(Id::new("find-anything")).area(area).frame(frame).show(ctx, |ui| {
            let width = (ctx.content_rect().width() - 2.0 * SPACE[4]).clamp(320.0, 560.0);
            ui.set_width(width);
            ui.spacing_mut().item_spacing = Vec2::new(SPACE[1], SPACE[0]);
            let r = search(ui, &mut self.query, "Find a page, setting, chat, Help topic or file");
            if self.focus { r.request_focus(); self.focus = false; }
            ui.add_space(SPACE[1]);
            let results: Vec<Item> = self.results().into_iter().cloned().collect();
            if results.is_empty() {
                ui.add_space(SPACE[1]);
                ui.label(RichText::new("No results. Try another word, or open Help (F1).").size(SMALL).color(t.muted));
                ui.add_space(SPACE[1]);
            }
            for (n, item) in results.iter().enumerate() {
                let (rect, row) = ui.allocate_exact_size(Vec2::new(width, CONTROL), Sense::click());
                if row.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) { self.at = n; }
                let on = n == self.at;
                if on { ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), t.surface2); }
                let y = rect.center().y;
                let kind_g = ui.painter().layout_no_wrap(item.kind.clone(), egui::FontId::proportional(CAPTION), t.muted);
                let room = rect.width() - kind_g.size().x - 3.0 * SPACE[2];
                let label_g = ui.painter().layout(item.label.clone(), egui::FontId::proportional(BODY), t.text, room);
                let label_w = label_g.size().x;
                ui.painter().galley(egui::pos2(rect.left() + SPACE[2], y - label_g.size().y.min(20.0) / 2.0), label_g, t.text);
                // A file or folder: the folder it is in, muted, after its name, cut to fit.
                let left = room - label_w - SPACE[2];
                if is_file(item) && left > 40.0 {
                    let mut job = egui::text::LayoutJob::simple_singleline(parent_of(&item.key).to_string(), egui::FontId::proportional(CAPTION), t.muted);
                    job.wrap = egui::text::TextWrapping { max_width: left, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
                    let g = ui.painter().layout_job(job);
                    ui.painter().galley(egui::pos2(rect.left() + SPACE[2] + label_w + SPACE[2], y - g.size().y / 2.0), g, t.muted);
                }
                ui.painter().galley(egui::pos2(rect.right() - SPACE[2] - kind_g.size().x, y - kind_g.size().y / 2.0), kind_g, t.muted);
                if row.clicked() { picked = Some(item.clone()); }
                row.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
            ui.add_space(SPACE[1]);
            ui.label(RichText::new("Up and Down to move, Enter to open, Esc to close").size(CAPTION).color(t.muted));
        });
        if self.query != before { self.at = 0; self.typed_at = Some(Instant::now()); if self.query.trim().is_empty() { self.files.clear(); } }
        if picked.is_some() || resp.should_close() { self.close(); }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn it(label: &str, kind: &str, words: &str) -> Item { Item { label: label.into(), kind: kind.into(), words: words.into(), page: "p".into(), key: String::new() } }
    fn list() -> Vec<Item> {
        vec![
            it("Chat", "Page", ""), it("Lab", "Page", "models forge"), it("Plugins", "Page", "extensions add-ons"), it("Settings", "Page", "preferences options"),
            it("Forge", "Tool", "lab merge"), it("Web search", "Setting", "search the web"), it("Effort", "Help", "low medium high max"),
            it("Searching settings", "Help", ""), it("Plan a trip", "Chat", ""),
        ]
    }
    #[test]
    fn nothing_typed_lists_the_pages_in_order() {
        let l = list();
        let r: Vec<_> = rank(&l, "  ", MAX).iter().map(|i| i.label.as_str()).collect();
        assert_eq!(r, ["Chat", "Lab", "Plugins", "Settings"]);
    }
    #[test]
    fn every_word_must_match_and_pages_come_before_help() {
        let l = list();
        let r: Vec<_> = rank(&l, "search", MAX).iter().map(|i| i.label.as_str()).collect();
        assert_eq!(r, ["Web search", "Searching settings"]);
        assert!(rank(&l, "web nothing", MAX).is_empty());
        // Found by its words, not only its name.
        assert_eq!(rank(&l, "extensions", MAX)[0].label, "Plugins");
        assert_eq!(rank(&l, "LAB", MAX)[0].label, "Lab");
    }
    #[test]
    fn a_label_that_starts_with_the_words_ranks_higher_within_a_kind() {
        let l = vec![it("Read aloud", "Setting", ""), it("Aloud voice", "Setting", "")];
        assert_eq!(rank(&l, "aloud", MAX)[0].label, "Aloud voice");
    }
    #[test]
    fn the_highlight_stays_on_the_list() {
        let mut f = Find::default();
        f.open(list());
        f.step(-1);
        assert_eq!(f.at, 0);
        f.step(10);
        assert_eq!(f.at, 3);
        f.query = "zzz".into();
        f.step(1);
        assert_eq!(f.at, 0);
    }
    #[test]
    fn files_from_the_index_go_under_the_fixed_results() {
        let mut f = Find::default();
        f.open(list());
        let t0 = Instant::now();
        // One letter: the index isn't asked.
        f.query = "s".into();
        assert_eq!(f.wants_files(t0), None);
        // Two letters, typing still going on: wait for the pause.
        f.query = "search".into();
        f.typed_at = Some(t0);
        assert_eq!(f.wants_files(t0), None);
        assert!(f.pending());
        assert_eq!(f.wants_files(t0 + PAUSE).as_deref(), Some("search"));
        f.asked = "search".into();
        assert_eq!(f.wants_files(t0 + PAUSE), None, "asked once");
        let answer = serde_json::json!({ "results": [
            { "path": "/home/me/Documents/search notes.txt", "name": "search notes.txt", "folder": false },
            { "path": "/home/me/Searches", "name": "Searches", "folder": true }
        ] });
        // An answer for an older query is dropped.
        f.set_files("sear", &answer);
        assert!(f.files.is_empty());
        f.set_files("search", &answer);
        let r: Vec<(&str, &str)> = f.results().iter().map(|i| (i.label.as_str(), i.kind.as_str())).collect();
        assert_eq!(r, [("Web search", "Setting"), ("Searching settings", "Help"), ("search notes.txt", FILE), ("Searches", FOLDER)]);
        assert_eq!(f.results()[2].key, "/home/me/Documents/search notes.txt");
        assert_eq!(parent_of("/home/me/Documents/search notes.txt"), "/home/me/Documents");
        assert_eq!(parent_of("C:\\Users\\me\\a.txt"), "C:\\Users\\me");
        // Nothing typed: pages only.
        f.query.clear();
        assert!(f.results().iter().all(|i| i.kind == "Page"));
    }
    #[test]
    fn files_are_capped_so_the_box_stays_short() {
        let mut f = Find::default();
        f.open(Vec::new());
        f.query = "x".into();
        let many: Vec<serde_json::Value> = (0..20).map(|i| serde_json::json!({ "path": format!("/r/x{i}"), "name": format!("x{i}") })).collect();
        f.set_files("x", &serde_json::json!({ "results": many }));
        assert_eq!(f.results().len(), FILES_MAX);
    }
}
