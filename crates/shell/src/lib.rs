//! The contract between Lightsmith's main window (`app/`) and its pages (`crates/pages/*`).
//!
//! Each page is its own crate and implements [`Page`]. The window owns the navigation rail, the brain connection and
//! the event stream; it calls `on_event` on every page for every brain event and `show` on the page in front.
//! Pages never block the drawing thread: network calls go through [`Ctx::spawn`], which runs them on a worker and
//! delivers the result to the page's `on_reply` on a later frame.
use serde_json::Value;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

pub use bob_talk::lock;
pub use bob_talk::net::Bob as Brain;

/// Where a page sits in the navigation rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Top group (Chat, Lab, ...).
    Main,
    /// Bottom group (Plugins, Settings).
    Footer,
}

/// One thing a page offers to Find anything (Ctrl+K): a setting, a chat, a Lab tool, a Help topic. The window lists
/// every page by its title on its own; `Page::finds` adds what is inside the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Findable {
    /// What the result list shows ("Web search").
    pub label: String,
    /// What kind of thing it is, shown beside the label and used for ranking: "Setting", "Chat", "Tool", "Help".
    pub kind: &'static str,
    /// Extra words that find it (its description, an old name), lowercase or not.
    pub words: String,
    /// Handed back to `Page::open_found` when it is picked.
    pub key: String,
}

/// What a background call hands back: the request's tag and the brain's answer or error.
#[derive(Debug, Clone)]
pub struct Reply {
    pub page: &'static str,
    pub tag: String,
    pub result: Result<Value, String>,
}

/// Shared state handed to every page each frame.
pub struct Ctx {
    pub brain: Brain,
    /// Set by a page to bring another page to the front (by id) at the end of this frame.
    pub go_to: Option<&'static str>,
    /// Status line text for the window footer (cleared each frame by the window).
    pub status: Option<String>,
    /// Pages to add to the rail at the end of this frame (installed plugins). They go after the Main pages, get
    /// `start` once, and then receive events like any other page.
    pub add_pages: Vec<Box<dyn Page>>,
    /// Ids of pages to take out of the rail at the end of this frame (a plugin removed). Core pages can't be removed.
    pub remove_pages: Vec<String>,
    /// The window's egui context, for changes that apply to the whole window (the theme, text size). Set by the app.
    pub window: Option<egui::Context>,
    tx: Sender<Reply>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Ctx {
    pub fn new(brain: Brain, repaint: impl Fn() + Send + Sync + 'static) -> (Self, Receiver<Reply>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (Ctx { brain, go_to: None, status: None, add_pages: Vec::new(), remove_pages: Vec::new(), window: None, tx, repaint: Arc::new(repaint) }, rx)
    }

    /// Runs a brain call off the drawing thread. `f` gets a clone of the brain client; its result arrives at the
    /// page whose id is `page`, through `Page::on_reply`, with `tag` to tell calls apart.
    pub fn spawn(&self, page: &'static str, tag: impl Into<String>, f: impl FnOnce(&Brain) -> Result<Value, String> + Send + 'static) {
        let (tx, brain, tag) = (self.tx.clone(), self.brain.clone(), tag.into());
        let wake = self.waker();
        std::thread::spawn(move || {
            let result = f(&brain);
            let _ = tx.send(Reply { page, tag, result });
            wake();
        });
    }

    /// A handle that asks the window to draw again (for page-owned threads).
    pub fn waker(&self) -> impl Fn() + Send + 'static {
        let r = self.repaint.clone();
        move || r()
    }
}

/// One page of the main window.
pub trait Page {
    /// Stable id, lowercase ("chat", "settings").
    fn id(&self) -> &'static str;
    /// Name in the navigation rail ("Chat").
    fn title(&self) -> &'static str;
    /// Line icon name from `crates/ui/line-icons.js`.
    fn icon(&self) -> &'static str;
    /// Other words Find anything matches the page by ("extensions" for Plugins).
    fn words(&self) -> &'static str { "" }
    /// What Find anything can reach inside this page. Called each time Find anything opens, so it is always current.
    fn finds(&self) -> Vec<Findable> { Vec::new() }
    /// Opens something this page listed in `finds` (by its key). The window has already brought the page to the front.
    fn open_found(&mut self, _key: &str, _cx: &mut Ctx) {}
    fn slot(&self) -> Slot { Slot::Main }
    /// True while the page needs the whole window (first-run setup): the window hides the rail until it is false.
    fn full_window(&self) -> bool { false }
    /// Whether the window may take this page out (`Ctx::remove_pages`). Only plugin pages say yes.
    fn removable(&self) -> bool { false }
    /// Called once, after the window opens, with the brain reachable or not.
    fn start(&mut self, _cx: &mut Ctx) {}
    /// The page came to the front again (not the first time). A page that shows settings kept on another page reads
    /// them here, so a change made in Settings applies without a restart.
    fn on_front(&mut self, _cx: &mut Ctx) {}
    /// Every event from the brain's `/api/events` stream, whether or not this page is in front.
    fn on_event(&mut self, _ev: &Value, _cx: &mut Ctx) {}
    /// The answer to a call this page started with `Ctx::spawn`.
    fn on_reply(&mut self, _r: Reply, _cx: &mut Ctx) {}
    /// Draws the page into the content area.
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx);
    /// True when the page has a menu of its own (the Lab's tool list) that the window shows in the rail, in place of
    /// the main pages, while the page is in front. The window puts "Back to menu" above it.
    fn has_side_menu(&self) -> bool { false }
    /// Draws that menu into the rail. Called before `show` in the same frame, only when `has_side_menu` is true and
    /// the main menu is not showing; a page draws the menu inside its own content when this was not called.
    fn side_menu(&mut self, _ui: &mut egui::Ui, _cx: &mut Ctx) {}
}

/// A `reminder` event from the brain (a reminder came due, a routine's tap on the shoulder, a watched page that
/// changed) as words: a title and the line under it (its time, and how it repeats).
pub fn reminder_words(ev: &Value) -> (String, String) {
    let s = |k: &str| ev.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let title = if ev.get("watch").is_some_and(|w| !w.is_null() && w != &Value::Bool(false)) { "Page watch" } else { "Reminder" };
    let mut under = Vec::new();
    let local = s("local");
    if !local.is_empty() { under.push(local.replacen('T', " ", 1)); }
    let every = s("every");
    if !every.is_empty() { under.push(format!("repeats every {every}")); }
    (format!("{title}: {}", s("text")), under.join(", "))
}

/// Whether a reminder event should come to the front (a pop-up over the window): always, except during quiet hours,
/// when only urgent ones do. In quiet hours the rest only go in the chat.
pub fn reminder_pops_up(ev: &Value) -> bool {
    let on = |k: &str| ev.get(k).and_then(|v| v.as_bool()) == Some(true);
    !on("quiet") || on("urgent")
}

#[cfg(test)]
mod reminder_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reminder_reads_plainly() {
        let ev = json!({ "type": "reminder", "text": "Stretch", "local": "2026-03-16T18:00", "every": "weekday", "quiet": false });
        assert_eq!(reminder_words(&ev), ("Reminder: Stretch".to_string(), "2026-03-16 18:00, repeats every weekday".to_string()));
        assert!(reminder_pops_up(&ev));
        let routine = json!({ "type": "reminder", "text": "Backups done", "routine": true });
        assert_eq!(reminder_words(&routine), ("Reminder: Backups done".to_string(), String::new()));
        assert_eq!(reminder_words(&json!({ "type": "reminder", "text": "Price fell", "watch": "shop" })).0, "Page watch: Price fell");
        // Quiet hours: only urgent ones pop up.
        assert!(!reminder_pops_up(&json!({ "quiet": true })));
        assert!(reminder_pops_up(&json!({ "quiet": true, "urgent": true })));
    }
}
