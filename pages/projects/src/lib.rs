//! Lightsmith's Projects page: what you have talked about, filed as topics under projects, every saved chat, and
//! one search across chats, summaries, topics and notes. It is Bob's Topics window (public/topics.js) on the brain's
//! local API, rebuilt to the UI spec:
//!
//! - GET /api/topics, /api/topics/messages?id=, /api/topics/forget-preview?id=&mode=
//! - POST /api/topics/pin, edit, accept, rename, merge, move, fade, forget, and POST /api/hk/run to sort chats now
//! - GET /api/chats for every saved chat and the chats tidied away; POST /api/pin { kind: "chats" } to pin one
//! - GET /api/search?q= for the search
//!
//! Opening a chat hands its id to the Chat page (`Ctx::open_chat`). The state lives here and in `model` (no
//! drawing, tested on plain JSON); `view` draws it.
pub mod model;
mod view;

use lightsmith_shell::{Ctx, Page, Reply, Slot};
use model::{ChatRow, Fade, Hit, Preview, Tidied, Topic, TopicMsg};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const ID: &str = "projects";
/// How long typing must pause before the search runs.
const SEARCH_PAUSE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab { Topics, Chats }

/// A topic being renamed: the fields as typed so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Rename { pub id: String, pub name: String, pub project: String }

/// A topic about to be forgotten: the choices and what the brain says will go.
#[derive(Clone, Debug, PartialEq)]
pub struct Forget { pub id: String, pub all: bool, pub pictures: bool, pub preview: Option<Preview> }

pub struct ProjectsPage {
    pub tab: Tab,
    pub query: String,
    /// The words the shown results are for, and when the words last changed.
    searched: String,
    typed_at: Option<Instant>,
    pub searching: bool,
    pub hits: Vec<Hit>,
    pub topics: Vec<Topic>,
    pub topics_loaded: bool,
    pub chats: Vec<ChatRow>,
    pub tidied: Vec<Tidied>,
    pub chats_loaded: bool,
    /// The topic shown on the right.
    pub selected: Option<String>,
    /// Each opened topic's messages, by topic id (None while loading).
    pub msgs: HashMap<String, Option<Vec<TopicMsg>>>,
    /// The note being edited, by topic id; it starts as the saved note.
    pub drafts: HashMap<String, String>,
    pub renaming: Option<Rename>,
    pub forgetting: Option<Forget>,
    /// The line under the header: (text, is a problem).
    pub note: Option<(String, bool)>,
    /// The window frame this page was last drawn in: a page coming back to the front fetches again.
    last_frame: Option<u64>,
}

impl Default for ProjectsPage { fn default() -> Self { Self::new() } }

impl ProjectsPage {
    pub fn new() -> Self {
        ProjectsPage {
            tab: Tab::Topics, query: String::new(), searched: String::new(), typed_at: None, searching: false, hits: vec![],
            topics: vec![], topics_loaded: false, chats: vec![], tidied: vec![], chats_loaded: false, selected: None,
            msgs: HashMap::new(), drafts: HashMap::new(), renaming: None, forgetting: None, note: None, last_frame: None,
        }
    }

    fn say(&mut self, text: impl Into<String>, problem: bool) { self.note = Some((text.into(), problem)); }

    pub fn topic(&self, id: &str) -> Option<&Topic> { self.topics.iter().find(|t| t.id == id) }

    /// Whether search results are showing instead of the tabs.
    pub fn in_search(&self) -> bool { model::searchable(&self.query) }

    pub fn load(&self, cx: &Ctx) {
        cx.spawn(ID, "topics", |b| b.get("/api/topics").and_then(model::checked));
        cx.spawn(ID, "chats", |b| b.get("/api/chats").and_then(model::checked));
    }

    fn load_msgs(&mut self, id: &str, cx: &Ctx) {
        self.msgs.insert(id.to_string(), None);
        let path = model::topic_msgs_path(id);
        cx.spawn(ID, format!("msgs:{}", id), move |b| b.get(&path).and_then(model::checked));
    }

    /// The words in the search field changed: the search runs once typing pauses.
    pub fn typed(&mut self) { self.typed_at = Some(Instant::now()); }

    /// Runs the search when typing has paused. Returns how long until it is due, if it is waiting.
    pub fn pump_search(&mut self, cx: &Ctx) -> Option<Duration> {
        let at = self.typed_at?;
        let left = SEARCH_PAUSE.saturating_sub(at.elapsed());
        if !left.is_zero() { return Some(left); }
        self.typed_at = None;
        self.search_now(cx);
        None
    }

    pub fn search_now(&mut self, cx: &Ctx) {
        let q = self.query.trim().to_string();
        if !model::searchable(&q) { self.hits.clear(); self.searched.clear(); self.searching = false; return; }
        if q == self.searched && !self.searching { return; }
        self.searching = true;
        self.searched = q.clone();
        let path = model::search_path(&q);
        cx.spawn(ID, format!("search:{}", q), move |b| b.get(&path).and_then(model::checked));
    }

    /// Shows a topic on the right and fetches where it came up.
    pub fn select(&mut self, id: &str, cx: &Ctx) {
        if self.selected.as_deref() == Some(id) { return; }
        self.selected = Some(id.to_string());
        self.renaming = None;
        self.forgetting = None;
        self.load_msgs(id, cx);
    }

    /// Opens a saved chat on the Chat page.
    pub fn open_chat(&mut self, id: &str, cx: &mut Ctx) {
        cx.open_chat = Some(id.to_string());
        cx.go_to = Some("chat");
    }

    /// A search result: a chat opens in Chat, a topic opens here.
    pub fn open_hit(&mut self, h: &Hit, cx: &mut Ctx) {
        match h.opens() {
            Some(model::Open::Chat(id)) => self.open_chat(&id, cx),
            Some(model::Open::Topic(id)) => { self.query.clear(); self.hits.clear(); self.searched.clear(); self.tab = Tab::Topics; self.select(&id, cx); }
            None => {}
        }
    }

    /// A change to a topic or chat: the answer's tag says what to fetch again and what to say.
    fn act(&self, tag: impl Into<String>, path: &'static str, body: Value, cx: &Ctx) {
        cx.spawn(ID, tag, move |b| b.post(path, &body));
    }

    pub fn pin_chat(&mut self, id: &str, pinned: bool, cx: &Ctx) {
        if let Some(c) = self.chats.iter_mut().find(|c| c.id == id) { c.pinned = pinned; }
        self.act("chats-changed", "/api/pin", model::pin_chat_body(id, pinned), cx);
    }

    pub fn pin_topic(&mut self, id: &str, pinned: bool, cx: &Ctx) {
        if let Some(t) = self.topics.iter_mut().find(|t| t.id == id) { t.pinned = pinned; }
        self.act("topics-changed", "/api/topics/pin", model::pin_topic_body(id, pinned), cx);
    }

    pub fn save_note(&mut self, id: &str, cx: &Ctx) {
        let Some(text) = self.drafts.get(id).cloned() else { return };
        self.act(format!("note-saved:{}", id), "/api/topics/edit", model::note_body(id, &text), cx);
    }

    pub fn accept(&mut self, id: &str, cx: &Ctx) {
        self.drafts.remove(id);
        self.act("topics-changed", "/api/topics/accept", json!({ "id": id }), cx);
    }

    pub fn rename(&mut self, cx: &Ctx) {
        let Some(r) = self.renaming.take() else { return };
        if r.name.trim().is_empty() { self.say("A topic needs a name.", true); self.renaming = Some(r); return; }
        self.act("renamed", "/api/topics/rename", model::rename_body(&r.id, &r.name, &r.project), cx);
    }

    pub fn merge(&mut self, id: &str, into: &str, cx: &Ctx) {
        self.selected = Some(into.to_string());
        self.load_msgs(into, cx);
        self.act("merged", "/api/topics/merge", model::merge_body(id, into), cx);
    }

    pub fn move_msg(&mut self, m: &TopicMsg, to: &str, cx: &Ctx) {
        if let Some(Some(list)) = self.selected.clone().and_then(|s| self.msgs.get_mut(&s).map(|x| x.as_mut())) { list.retain(|x| x.msg_id != m.msg_id || x.session != m.session); }
        self.act("moved", "/api/topics/move", model::move_body(m, to), cx);
    }

    pub fn fade(&mut self, id: &str, f: Option<Fade>, cx: &Ctx) {
        if let Some(t) = self.topics.iter_mut().find(|t| t.id == id) { t.fade = f.clone(); }
        let tag = if f.is_some() { "faded" } else { "kept" };
        self.act(tag, "/api/topics/fade", model::fade_body(id, f.as_ref()), cx);
    }

    /// Starts "Forget": the brain says first what would go.
    pub fn ask_forget(&mut self, id: &str, all: bool, cx: &Ctx) {
        let pictures = self.forgetting.as_ref().filter(|f| f.id == id).map(|f| f.pictures).unwrap_or(false);
        self.forgetting = Some(Forget { id: id.to_string(), all, pictures, preview: None });
        self.renaming = None;
        let path = model::forget_preview_path(id, all);
        cx.spawn(ID, format!("preview:{}", id), move |b| b.get(&path).and_then(model::checked));
    }

    pub fn forget(&mut self, cx: &Ctx) {
        let Some(f) = self.forgetting.take() else { return };
        self.act("forgot", "/api/topics/forget", model::forget_body(&f.id, f.all, f.pictures), cx);
    }

    pub fn sort_now(&mut self, cx: &Ctx) {
        self.act("sorting", "/api/hk/run", json!({}), cx);
    }
}

impl Page for ProjectsPage {
    fn id(&self) -> &'static str { ID }
    fn title(&self) -> &'static str { "Projects" }
    fn icon(&self) -> &'static str { "books" }
    fn slot(&self) -> Slot { Slot::Main }

    fn start(&mut self, cx: &mut Ctx) { self.load(cx); }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        match ev.get("type").and_then(Value::as_str).unwrap_or("") {
            // Back after a gap, or housekeeping finished filing chats into topics.
            "quick-connected" | "tidy-done" => self.load(cx),
            _ => {}
        }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        let tag = r.tag.as_str();
        match (tag, r.result) {
            ("topics", Ok(v)) => {
                self.topics = model::topics(&v);
                self.topics_loaded = true;
                // Drafts of topics that are gone go too.
                let ids: Vec<String> = self.topics.iter().map(|t| t.id.clone()).collect();
                self.drafts.retain(|k, _| ids.contains(k));
                if self.selected.as_ref().is_some_and(|s| !ids.contains(s)) { self.selected = None; }
                if self.selected.is_none() { if let Some(id) = ids.first().cloned() { self.select(&id, cx); } }
            }
            ("chats", Ok(v)) => { let (c, t) = model::chats(&v); self.chats = c; self.tidied = t; self.chats_loaded = true; }
            ("topics" | "chats", Err(e)) => { self.topics_loaded = true; self.chats_loaded = true; self.say(e, true); }
            (t, res) if t.starts_with("msgs:") => {
                let id = &t[5..];
                match res { Ok(v) => { self.msgs.insert(id.to_string(), Some(model::topic_msgs(&v))); } Err(e) => { self.msgs.insert(id.to_string(), Some(vec![])); self.say(e, true); } }
            }
            (t, res) if t.starts_with("search:") => {
                // An answer for words no longer in the field is dropped.
                if t[7..] != *self.searched { return; }
                self.searching = false;
                match res { Ok(v) => self.hits = model::hits(&v), Err(e) => { self.hits.clear(); self.say(e, true); } }
            }
            (t, res) if t.starts_with("preview:") => {
                let id = &t[8..];
                let Some(f) = self.forgetting.as_mut().filter(|f| f.id == id) else { return };
                match res { Ok(v) => f.preview = Some(model::preview(&v)), Err(e) => { self.forgetting = None; self.say(e, true); } }
            }
            (_, Err(e)) => { self.say(e, true); self.load(cx); }
            (t, Ok(v)) => {
                let (t, about) = t.split_once(':').unwrap_or((t, ""));
                let words = match t {
                    "note-saved" => {
                        // Shown as saved at once; the list fetched next confirms it.
                        if let Some(text) = self.drafts.remove(about) { if let Some(tp) = self.topics.iter_mut().find(|x| x.id == about) { tp.note = text; tp.suggested = None; } }
                        Some("Note saved. Your words are kept; later updates from the assistant show as a suggestion.".to_string()) }
                    "renamed" => Some("Topic renamed.".into()),
                    "merged" => Some("Topics merged.".into()),
                    "moved" => Some("Message moved.".into()),
                    "faded" => Some("Housekeeping will ask before forgetting it.".into()),
                    "kept" => Some("It stays until you forget it.".into()),
                    "forgot" => { self.selected = None; Some(model::forgot_line(&v)) }
                    "sorting" => Some(if v.get("busy") == Some(&Value::Bool(true)) { "Already sorting chats into topics.".into() } else { "Sorting chats into topics. This page fills in as it goes; it needs a model loaded and can take a few minutes.".into() }),
                    _ => None,
                };
                if let Some(w) = words { self.say(w, false); }
                self.load(cx);
                if let Some(id) = self.selected.clone() { if matches!(t, "merged" | "moved" | "forgot") { self.load_msgs(&id, cx); } }
            }
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        // Back in front after another page: what changed meanwhile (new chats, pins made in Chat) shows.
        let frame = ui.ctx().cumulative_frame_nr();
        if self.last_frame.is_some_and(|f| f + 1 < frame) { self.load(cx); }
        self.last_frame = Some(frame);
        view::show(self, ui, cx);
        if let Some(wait) = self.pump_search(cx) { ui.ctx().request_repaint_after(wait); }
    }
}
