//! Lightsmith's chat page: the chat list, the conversation with its reasoning panels and approval cards, and the
//! composer (attachments, Effort, Send and Stop). It is Bob's chat page (public/index.html, app.js, think-bubble.js,
//! effort.js) on the brain's local API:
//!
//! - GET /api/chats and /api/history?session= for the list and a chat's saved messages
//! - POST /api/chat { sessionId, text, effort, refs } to ask; the reply streams on /api/events
//! - POST /api/approve for cards, POST /api/stop to stop
//! - POST /api/refs?kind=chat&name= (the image's bytes) for attachments
//! - GET /api/settings for "Show reasoning", "Plain status messages" and "Effort on one model"
//!
//! The state lives in `model` (no drawing, tested on a fake event stream); `view` draws it.
pub mod model;
mod view;

use egui_commonmark::CommonMarkCache;
use lightsmith_shell::{Brain, Ctx, Page, Reply, Slot};
use model::{Attachment, ChatInfo, Conversation, Effort};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

const ID: &str = "chat";

pub struct ChatPage {
    pub conv: Conversation,
    pub chats: Vec<ChatInfo>,
    pub search: String,
    pub input: String,
    pub effort: Effort,
    /// "Effort on one model" (soloEffort): changes what each level's hint says.
    pub solo: bool,
    /// "Plain status messages": the reasoning panel keeps one work line.
    pub plain: bool,
    pub attach: Vec<Attachment>,
    pub uploading: usize,
    /// The line above the composer: (text, is a problem).
    pub note: Option<(String, bool)>,
    pub connected: bool,
    pub status: String,
    md: CommonMarkCache,
    stick: bool,
    /// A chat was opened (at start: the most recent one, once the list is in).
    opened: bool,
}

impl Default for ChatPage { fn default() -> Self { Self::new() } }

impl ChatPage {
    pub fn new() -> Self {
        ChatPage {
            conv: Conversation::new("main", true), chats: vec![], search: String::new(), input: String::new(), effort: Effort::Low,
            solo: false, plain: false, attach: vec![], uploading: 0, note: None, connected: false, status: String::new(),
            md: CommonMarkCache::default(), stick: true, opened: false,
        }
    }

    fn say(&mut self, text: impl Into<String>, problem: bool) { self.note = Some((text.into(), problem)); }

    /// The Effort that goes with the next message: Low while Gaming mode holds it there.
    pub fn effort_now(&self) -> Effort { if self.conv.gaming == Some(true) { Effort::Low } else { self.effort } }

    fn load_chats(&self, cx: &Ctx) { cx.spawn(ID, "chats", |b| b.get("/api/chats")); }

    fn load_history(&self, cx: &Ctx) {
        let sid = self.conv.session().to_string();
        cx.spawn(ID, format!("history:{}", sid), move |b| b.get(&format!("/api/history?session={}", enc(&sid))));
    }

    /// Opens a saved chat. Not while a reply is being written here: its events belong to this chat.
    pub fn open_chat(&mut self, id: &str, cx: &mut Ctx) {
        if id == self.conv.session() && self.opened { return; }
        if self.conv.busy() { self.say("A reply is still being written here. Wait for it to finish, or stop it, before you switch chats.", false); return; }
        self.opened = true;
        self.conv = Conversation::new(id, self.conv.think_on);
        self.note = None;
        self.stick = true;
        self.load_history(cx);
    }

    /// Starts an empty chat; it joins the list once it has a message.
    pub fn new_chat(&mut self, cx: &mut Ctx) {
        if self.conv.busy() { self.say("A reply is still being written here. Wait for it to finish, or stop it, before you start a new chat.", false); return; }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        self.opened = true;
        self.conv = Conversation::new(&model::new_chat_id(now), self.conv.think_on);
        self.note = None;
        self.stick = true;
        let _ = cx;
    }

    pub fn send(&mut self, cx: &mut Ctx) {
        let text = self.input.trim().to_string();
        if text.is_empty() { return; }
        if self.uploading > 0 { self.say("Wait for the images to finish uploading.", false); return; }
        self.input.clear();
        let body = model::chat_body(self.conv.session(), &text, self.effort_now(), &self.attach);
        self.conv.said(&text, self.attach.len());
        self.attach.clear();
        self.note = None;
        self.stick = true;
        cx.spawn(ID, "send", move |b| b.post("/api/chat", &body));
    }

    pub fn stop(&mut self, cx: &mut Ctx) { cx.spawn(ID, "stop", |b| b.post("/api/stop", &json!({}))); }

    /// Answers a card: `how` is "yes", "no", "all", "today" or "pick:<choice>" (see CardState::answer_body).
    pub fn answer(&mut self, id: &str, how: &str, cx: &mut Ctx) {
        let Some(card) = self.conv.cards.get_mut(id) else { return };
        if card.answer.is_some() { return; }
        let (body, words) = card.answer_body(how);
        card.answer = Some(words.clone());
        if let Some(c) = self.conv.chat.msgs.iter_mut().filter_map(|m| m.card.as_mut()).find(|c| c.id == id) { c.answer = Some(words); }
        cx.spawn(ID, "approve", move |b| b.post("/api/approve", &body));
    }

    /// Reads each file on a worker, checks it and uploads it to the brain's image store; it joins the next message.
    pub fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Ctx) {
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let size = std::fs::metadata(&p).map(|m| m.len() as usize).unwrap_or(0);
            if let Err(e) = model::check_attach(&name, size, self.attach.len() + self.uploading) { self.say(e, true); continue; }
            self.uploading += 1;
            cx.spawn(ID, format!("upload:{}:{}", size, name), move |b| {
                let bytes = std::fs::read(&p).map_err(|e| format!("Couldn't read {}: {}", name, e))?;
                upload(b, &name, &bytes)
            });
        }
    }

    fn apply_settings(&mut self, v: &Value, cx: &mut Ctx) {
        let think = v.get("thinkBubble").and_then(|x| x.as_bool()) != Some(false);
        self.solo = v.get("soloEffort").and_then(|x| x.as_bool()) == Some(true);
        self.plain = v.get("statusJokes").and_then(|x| x.as_bool()) == Some(false);
        if think != self.conv.think_on {
            self.conv.think_on = think;
            if !self.conv.busy() && self.opened { self.load_history(cx); }
        }
    }

    fn status_from(&mut self, ev: &Value) {
        let state = ev.get("state").and_then(|x| x.as_str()).unwrap_or("");
        // The brain names the model in `model` (older builds: `label`).
        let label = ["label", "model"].iter().find_map(|k| ev.get(*k).and_then(|x| x.as_str()).filter(|x| !x.is_empty())).unwrap_or("");
        let with = |w: &str| if label.is_empty() { w.to_string() } else { format!("{} · {}", w, label) };
        self.status = match state {
            "" => return,
            "idle" | "ready" => with("Ready"),
            "waking" | "loading" => with("Loading model"),
            "thinking" | "busy" => with("Working"),
            other => { let mut c = other.chars(); match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() } }
        };
    }
}

/// Percent-encodes a query value.
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

/// POST /api/refs?kind=chat&name=: the image's bytes, with Lightsmith's header. A time limit on connecting only.
pub fn upload(b: &Brain, name: &str, bytes: &[u8]) -> Result<Value, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(5))).http_status_as_error(false).build().into();
    let mut r = agent.post(&format!("{}/api/refs?kind=chat&name={}", b.base, enc(name)))
        .header("x-bob", "1")
        .header("content-type", "application/octet-stream")
        .send(bytes)
        .map_err(|_| "Can't reach the brain. Check that it is running.".to_string())?;
    let ok = r.status().is_success();
    let text = r.body_mut().read_to_string().unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if ok { Ok(v) } else { Err(v.get("error").and_then(|e| e.as_str()).unwrap_or("The brain refused the image.").to_string()) }
}

impl Page for ChatPage {
    fn id(&self) -> &'static str { ID }
    fn title(&self) -> &'static str { "Chat" }
    fn icon(&self) -> &'static str { "talk" }
    fn slot(&self) -> Slot { Slot::Main }

    fn start(&mut self, cx: &mut Ctx) {
        cx.spawn(ID, "settings", |b| b.get("/api/settings"));
        self.load_chats(cx);
    }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        let t = ev.get("type").and_then(|x| x.as_str()).unwrap_or("");
        match t {
            "quick-connected" => {
                // Back after a gap: what was missed is in the saved chat.
                if !self.connected && self.opened && !self.conv.busy() { self.load_history(cx); }
                self.connected = true;
                self.load_chats(cx);
            }
            "quick-lost" => self.connected = false,
            "status" => self.status_from(ev),
            _ => {}
        }
        if self.conv.on_event(ev) { self.stick = true; }
        if t == "done" && ev.get("sessionId").is_some() { self.load_chats(cx); }
        if self.conv.reload && !self.conv.busy() { self.conv.reload = false; self.load_history(cx); }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        let tag = r.tag.as_str();
        match (tag, r.result) {
            ("settings", Ok(v)) => self.apply_settings(&v, cx),
            ("chats", Ok(v)) => {
                self.chats = model::parse_chats(&v);
                if !self.opened {
                    // The chat last talked in (pinned or not).
                    let first = self.chats.iter().max_by_key(|c| c.touched).map(|c| c.id.clone()).unwrap_or_else(|| "main".into());
                    self.open_chat(&first, cx);
                }
            }
            (t, Ok(v)) if t.starts_with("history:") => {
                if &t["history:".len()..] == self.conv.session() && !self.conv.busy() { self.conv.load_history(&v); self.stick = true; }
            }
            ("send", Ok(v)) => { if let Some(q) = model::queued_line(&v) { self.say(q, false); } }
            (t, res) if t.starts_with("upload:") => {
                self.uploading = self.uploading.saturating_sub(1);
                let mut it = t["upload:".len()..].splitn(2, ':');
                let bytes = it.next().and_then(|b| b.parse().ok()).unwrap_or(0);
                let name = it.next().unwrap_or("").to_string();
                match res {
                    Ok(v) => match v.get("id").and_then(|i| i.as_str()) {
                        Some(id) => self.attach.push(Attachment { id: id.into(), name, bytes }),
                        None => self.say(format!("The brain didn't store {}.", name), true),
                    },
                    Err(e) => self.say(e, true),
                }
            }
            ("settings" | "chats", Err(_)) => {} // the rail already says the brain isn't connected
            (_, Err(e)) => self.say(e, true),
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) { view::show(self, ui, cx); }
}
