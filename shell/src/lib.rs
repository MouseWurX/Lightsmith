//! The contract between Lightsmith's main window (`app/`) and its pages (`pages/*`).
//!
//! Each page is its own crate and implements [`Page`]. The window owns the navigation rail, the brain connection and
//! the event stream; it calls `on_event` on every page for every brain event and `show` on the page in front.
//! Pages never block the drawing thread: network calls go through [`Ctx::spawn`], which runs them on a worker and
//! delivers the result to the page's `on_reply` on a later frame.
pub mod prefs;

use serde_json::Value;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

pub use bob_talk::net::Bob as Brain;
/// The brain client's helpers (the passcode lock's cookie) for pages with their own HTTP calls.
pub use bob_talk::net;
pub use prefs::LocalPrefs;

/// Where a page sits in the navigation rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Top group (Chat, Lab, ...).
    Main,
    /// Bottom group (Plugins, Settings).
    Footer,
    /// Not in the rail: opened from another page (Data tools, from Settings).
    Hidden,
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
    /// Set when the person using the app changed (another profile signed in): the window starts every page again,
    /// so nothing of the one before stays on screen.
    pub restart_pages: bool,
    /// Lightsmith's own switches, shared by the settings page and the window. In memory only until the window
    /// sets it to `LocalPrefs::shared()` (prefs.json), so tests never touch the real file.
    pub prefs: LocalPrefs,
    /// Setting keys saved this frame (by the settings page), so the window can act on the ones it owns.
    pub saved: Vec<String>,
    /// The window's egui context, for changes that apply to the whole window (the theme, text size). Set by the app.
    pub window: Option<egui::Context>,
    tx: Sender<Reply>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Ctx {
    pub fn new(brain: Brain, repaint: impl Fn() + Send + Sync + 'static) -> (Self, Receiver<Reply>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (Ctx { brain, go_to: None, status: None, add_pages: Vec::new(), remove_pages: Vec::new(), restart_pages: false, prefs: LocalPrefs::open(None), saved: Vec::new(), window: None, tx, repaint: Arc::new(repaint) }, rx)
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
    /// Line icon name from `ui/line-icons.js`.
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
    /// Every event from the brain's `/api/events` stream, whether or not this page is in front.
    fn on_event(&mut self, _ev: &Value, _cx: &mut Ctx) {}
    /// The answer to a call this page started with `Ctx::spawn`.
    fn on_reply(&mut self, _r: Reply, _cx: &mut Ctx) {}
    /// Every frame, whether or not this page is in front (work that must go on in the background, such as
    /// listening for the wake word). `ctx` asks for the next frame.
    fn tick(&mut self, _ctx: &egui::Context, _cx: &mut Ctx) {}
    /// Draws the page into the content area.
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx);
}
