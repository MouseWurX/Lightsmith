//! Lightsmith's chat page: the chat list, the conversation with its reasoning panels and approval cards, and the
//! composer (attachments, Effort, Send and Stop). It is Bob's chat page (public/index.html, app.js, think-bubble.js,
//! effort.js) on the brain's local API:
//!
//! - GET /api/chats and /api/history?session= for the list and a chat's saved messages
//! - GET /api/chat-heads for the company chat heads and which chats are working
//! - POST /api/chat { sessionId, text, effort, refs } to ask; the reply streams on /api/events
//! - POST /api/approve for cards, POST /api/stop to stop
//! - POST /api/refs?kind=chat&name= (the image's bytes) for attachments
//! - GET /api/settings for "Show reasoning", "Plain status messages", "Effort on one model" and Size
//! - GET and POST /api/chat-hat for who answers in the chat (Automatic, or a specialist)
//! - POST /api/walk-key and /api/walk-run for the walk-through card
//! - POST /api/settings { sessionCtx } when Size changes (the chat memory meter beside it reads chat-fill events)
//!
//! The state lives in `model` (no drawing, tested on a fake event stream); `view` draws it. Incognito chats and "Sum up
//! and carry on" are in `extras`, and deleting chats from the list in `remove`, with the calls they use.
pub mod extras;
pub mod model;
pub mod remove;
mod view;
pub mod voice;

use egui_commonmark::CommonMarkCache;
use lightsmith_shell::{Brain, Ctx, Findable, Page, Reply, Slot};
use model::{Answers, Attachment, ChatInfo, Conversation, Effort, HeadInfo, WalkNext};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

const ID: &str = "chat";

pub struct ChatPage {
    pub conv: Conversation,
    pub chats: Vec<ChatInfo>,
    /// The company chat heads that are on, and the chats with a job running or waiting (/api/chat-heads).
    pub heads: Vec<HeadInfo>,
    pub working: Vec<String>,
    pub search: String,
    /// The chat list is out, over the conversation. Otherwise only its edge shows, beside the main menu; the pointer
    /// on the edge brings it out.
    pub list_open: bool,
    /// When the pointer came to the edge, or left the list; and that the edge may bring it out (not straight after it
    /// went back under the pointer).
    list_since: Option<f64>,
    list_ready: bool,
    pub input: String,
    pub effort: Effort,
    /// "Effort on one model" (soloEffort): changes what each level's hint says.
    pub solo: bool,
    /// The reasoning panel keeps one plain work line (Bob's joke status lines are gone; always on).
    pub plain: bool,
    /// Size: the main chat's memory (sessionCtx.normal); None is Automatic.
    pub size: Option<u64>,
    /// sessionCtx as the brain has it, so a Size change keeps the other sessions' sizes.
    pub session_ctx: Value,
    /// Who answers in this chat.
    pub answers: Answers,
    pub attach: Vec<Attachment>,
    pub uploading: usize,
    /// The line above the composer: (text, is a problem).
    pub note: Option<(String, bool)>,
    pub connected: bool,
    pub status: String,
    /// A message being edited in place: (message index, the words so far).
    pub editing: Option<(usize, String)>,
    /// A message waiting for "Delete" to be confirmed.
    pub confirm_delete: Option<usize>,
    /// "Read replies aloud": each finished reply in this chat is read with the brain's voice. Off unless turned on.
    pub read_replies: bool,
    /// Push-to-talk is recording.
    pub dictating: bool,
    /// Jobs (Settings, Jobs): "Stop after this step" beside Stop, and file:line links in replies with the editor they open.
    pub soft_stop: bool,
    pub file_links: bool,
    pub editor: String,
    player: voice::Player,
    recorder: voice::Recorder,
    /// Spoken audio arriving from /api/speak (a WAV, or what went wrong).
    audio: (Sender<Result<Vec<u8>, String>>, Receiver<Result<Vec<u8>, String>>),
    md: CommonMarkCache,
    stick: bool,
    /// A chat was opened (at start: the most recent one, once the list is in).
    opened: bool,
    pub extras: extras::Extras,
    pub remove: remove::Remove,
}

impl Default for ChatPage { fn default() -> Self { Self::new() } }

impl ChatPage {
    pub fn new() -> Self {
        ChatPage {
            conv: Conversation::new("main", true), chats: vec![], heads: vec![], working: vec![], search: String::new(), list_open: false, list_since: None, list_ready: false, input: String::new(), effort: Effort::Low,
            solo: false, plain: true, size: None, session_ctx: json!({}), answers: Answers::default(), attach: vec![], uploading: 0, note: None, connected: false, status: String::new(),
            editing: None, confirm_delete: None, read_replies: false, dictating: false, soft_stop: false, file_links: false, editor: "vscode".into(), player: voice::Player::new(), recorder: voice::Recorder::new(),
            audio: channel(), md: CommonMarkCache::default(), stick: true, opened: false,
            extras: Default::default(), remove: Default::default(),
        }
    }

    fn say(&mut self, text: impl Into<String>, problem: bool) { self.note = Some((text.into(), problem)); }

    /// The Effort that goes with the next message: Low while Gaming mode holds it there.
    pub fn effort_now(&self) -> Effort { if self.conv.gaming == Some(true) { Effort::Low } else { self.effort } }

    /// Puts the chat list away; the next time it opens it shows every chat again.
    pub fn close_list(&mut self) { self.list_open = false; self.list_since = None; self.list_ready = false; self.search.clear(); self.remove = Default::default(); }

    fn load_chats(&self, cx: &Ctx) { cx.spawn(ID, "chats", |b| b.get("/api/chats")); self.load_heads(cx); }

    fn load_heads(&self, cx: &Ctx) {
        let sid = self.conv.session().to_string();
        cx.spawn(ID, "heads", move |b| b.get(&format!("/api/chat-heads?session={}", enc(&sid))));
    }

    /// The company head this chat belongs to, when it is on.
    pub fn head(&self) -> Option<&HeadInfo> { self.heads.iter().find(|h| h.session == self.conv.session()) }

    fn load_history(&self, cx: &Ctx) {
        let sid = self.conv.session().to_string();
        let s2 = sid.clone();
        self.load_answers(cx);
        cx.spawn(ID, format!("history:{}", sid), move |b| b.get(&format!("/api/history?session={}", enc(&sid))));
        cx.spawn(ID, format!("turn-changes:{}", s2), move |b| b.get(&format!("/api/turn-changes?session={}", enc(&s2))));
    }

    fn load_answers(&self, cx: &Ctx) {
        let sid = self.conv.session().to_string();
        cx.spawn(ID, format!("answers:{sid}"), move |b| b.get(&format!("/api/chat-hat?session={}", enc(&sid))));
    }

    /// Picks who answers in this chat from the next message on ("" is Automatic).
    pub fn set_answers(&mut self, hat: &str, cx: &mut Ctx) {
        if hat == self.answers.hat { return; }
        self.answers.hat = hat.into();
        let body = json!({ "sessionId": self.conv.session(), "hat": hat });
        cx.spawn(ID, "answers-set", move |b| b.post("/api/chat-hat", &body));
    }

    /// Done on a walk-through card: the next step, the key saved first, or the whole answer.
    pub fn walk_done(&mut self, id: &str, cx: &mut Ctx) {
        let Some(card) = self.conv.cards.get_mut(id) else { return };
        let next = card.walk_done();
        self.walk_on(id, next, cx);
    }

    fn walk_on(&mut self, id: &str, next: WalkNext, cx: &mut Ctx) {
        match next {
            WalkNext::Stay => {}
            WalkNext::Finish => self.answer(id, "yes", cx),
            WalkNext::SaveKey(body) => cx.spawn(ID, format!("walk-key:{id}"), move |b| b.post("/api/walk-key", &body)),
        }
    }

    /// Run on a walk-through step: the brain runs the step's own command, with every check it has.
    pub fn walk_run(&mut self, id: &str, cx: &mut Ctx) {
        let Some((n, body)) = self.conv.cards.get_mut(id).and_then(|c| c.walk_run()) else { return };
        cx.spawn(ID, format!("walk-run:{n}:{id}"), move |b| b.post("/api/walk-run", &body));
    }

    /// Size: the main chat's memory, saved in Settings (POST /api/settings). The model loads at the new size with the
    /// next message.
    pub fn set_size(&mut self, size: Option<u64>, cx: &mut Ctx) {
        if size == self.size { return; }
        let body = model::size_body(&self.session_ctx, size);
        self.size = size;
        if let Some(sc) = body.get("sessionCtx") { self.session_ctx = sc.clone(); }
        cx.spawn(ID, "size", move |b| b.post("/api/settings", &body));
    }

    /// Whether this system has voice at all (Windows, macOS, Linux). The brain may still have no voice set up; it says so.
    pub fn can_speak(&self) -> bool { cfg!(any(windows, target_os = "macos", target_os = "linux")) }

    /// Reads text aloud with the brain's voice (/api/speak). The audio comes back on a worker; `pump_voice` plays it.
    pub fn read_aloud(&mut self, text: &str, cx: &mut Ctx) {
        let body = model::speak_body(text);
        if body["text"].as_str().unwrap_or("").is_empty() { return; }
        let (tx, base, wake) = (self.audio.0.clone(), cx.brain.base.clone(), cx.waker());
        std::thread::spawn(move || { let _ = tx.send(speak(&base, &body)); wake(); });
    }

    pub fn stop_reading(&mut self) { self.player.stop(); while self.audio.1.try_recv().is_ok() {} }
    pub fn reading(&self) -> bool { self.player.playing() }

    /// Push-to-talk: the first press starts recording, the second stops it and sends what was said as a message.
    pub fn dictate(&mut self, cx: &mut Ctx) {
        if !self.dictating {
            match self.recorder.start() { Ok(()) => { self.stop_reading(); self.dictating = true; self.say("Listening. Press Stop and send when you're done.", false); } Err(e) => self.say(e, true) }
            return;
        }
        self.dictating = false;
        match self.recorder.stop() {
            Ok(wav) => self.send_recording(wav, cx),
            Err(e) => self.say(e, true),
        }
    }

    /// Sends a recording to be transcribed; the words are sent as a message.
    pub fn send_recording(&mut self, wav: Vec<u8>, cx: &mut Ctx) {
        self.say("Transcribing.", false);
        cx.spawn(ID, "heard", move |b| transcribe(b, &wav));
    }

    pub fn mic_level(&self) -> f32 { self.recorder.level() }

    /// Each frame: plays audio that arrived, and finishes a recording that stopped by itself (the 5-minute cap).
    pub fn pump_voice(&mut self, cx: &mut Ctx) {
        while let Ok(r) = self.audio.1.try_recv() {
            match r.and_then(|wav| self.player.play(&wav)) { Ok(()) => {} Err(e) => self.say(e, true) }
        }
        if self.dictating && !self.recorder.recording() { self.dictate(cx); }
    }

    fn id_of(&self, i: usize) -> Option<String> { self.conv.meta.get(&i).map(|m| m.id.clone()).filter(|x| !x.is_empty()) }

    /// Try again (`edit` None) or Edit your message `i` with new words, then send it again. The brain takes back what
    /// came after it and keeps it as an earlier version. The chat is loaded again before the reply starts, so the
    /// reply lands on the changed chat.
    pub fn redo(&mut self, edit: Option<(usize, String)>, effort: Effort, cx: &mut Ctx) {
        if self.conv.busy() { self.say("A reply is still being written here. Wait for it to finish, or stop it first.", false); return; }
        let sid = self.conv.session().to_string();
        let body = match &edit {
            Some((i, text)) => match self.id_of(*i) { Some(id) => model::redo_body(&sid, Some(&id), Some(text.trim())), None => return },
            None => model::redo_body(&sid, None, None),
        };
        self.editing = None;
        self.stick = true;
        cx.spawn(ID, format!("redo:{}", effort.key()), move |b| {
            let r = b.post("/api/chat/redo", &body)?;
            let history = b.get(&format!("/api/history?session={}", enc(&sid)))?;
            Ok(json!({ "redo": r, "history": history }))
        });
    }

    /// Changes the words of a reply in place (nothing is sent).
    pub fn edit_reply(&mut self, i: usize, text: String, cx: &mut Ctx) {
        let Some(id) = self.id_of(i) else { return };
        self.editing = None;
        let body = json!({ "sessionId": self.conv.session(), "id": id, "text": text.trim() });
        cx.spawn(ID, "changed", move |b| b.post("/api/chat/msg-edit", &body));
    }

    /// Deletes a message: yours with the reply to it, or just a reply.
    pub fn delete(&mut self, i: usize, cx: &mut Ctx) {
        self.confirm_delete = None;
        let Some(id) = self.id_of(i) else { return };
        let body = json!({ "sessionId": self.conv.session(), "id": id });
        cx.spawn(ID, "changed", move |b| b.post("/api/chat/msg-delete", &body));
    }

    pub fn save_test(&mut self, i: usize, cx: &mut Ctx) {
        let Some(id) = self.id_of(i) else { return };
        let body = json!({ "sessionId": self.conv.session(), "id": id });
        cx.spawn(ID, "save-test", move |b| b.post("/api/chat/save-test", &body));
    }

    /// Keeps a reply, with your question and every step, in the Lab's lesson set "From my chats".
    pub fn save_lesson(&mut self, i: usize, cx: &mut Ctx) {
        let Some(id) = self.id_of(i) else { return };
        let body = json!({ "sessionId": self.conv.session(), "id": id });
        cx.spawn(ID, "save-lesson", move |b| b.post("/api/chat/save-lesson", &body));
    }

    /// Puts back the files, notes and memory your message's turn changed.
    pub fn undo_changes(&mut self, i: usize, cx: &mut Ctx) {
        let Some(id) = self.id_of(i) else { return };
        let body = json!({ "sessionId": self.conv.session(), "askId": id });
        cx.spawn(ID, "undo", move |b| b.post("/api/turn-undo", &body));
    }

    /// Opens a saved chat. Not while a reply is being written here: its events belong to this chat.
    pub fn open_chat(&mut self, id: &str, cx: &mut Ctx) {
        if id == self.conv.session() && self.opened { return; }
        if self.conv.busy() { self.say("A reply is still being written here. Wait for it to finish, or stop it, before you switch chats.", false); return; }
        self.leave(cx);
        self.opened = true;
        let (think, redo) = (self.conv.think_on, self.conv.redo_on);
        let (rented, rent_on) = (self.conv.rented.clone(), self.conv.rent_on);
        self.conv = Conversation::new(id, think);
        self.conv.redo_on = redo;
        self.conv.rented = rented;
        self.conv.rent_on = rent_on;
        self.editing = None;
        self.confirm_delete = None;
        self.note = None;
        self.stick = true;
        self.load_history(cx);
    }

    /// Starts an empty chat; it joins the list once it has a message.
    pub fn new_chat(&mut self, cx: &mut Ctx) {
        if self.conv.busy() { self.say("A reply is still being written here. Wait for it to finish, or stop it, before you start a new chat.", false); return; }
        self.leave(cx);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        self.opened = true;
        let (think, redo) = (self.conv.think_on, self.conv.redo_on);
        let (rented, rent_on) = (self.conv.rented.clone(), self.conv.rent_on);
        self.conv = Conversation::new(&model::new_chat_id(now), think);
        self.conv.redo_on = redo;
        self.conv.rented = rented;
        self.conv.rent_on = rent_on;
        self.editing = None;
        self.confirm_delete = None;
        self.note = None;
        self.stick = true;
        self.load_answers(cx);
    }

    pub fn send(&mut self, cx: &mut Ctx) {
        let text = self.input.trim().to_string();
        if text.is_empty() { return; }
        if self.uploading > 0 { self.say("Wait for the images to finish uploading.", false); return; }
        self.input.clear();
        let mut body = model::chat_body(self.conv.session(), &text, self.effort_now(), &self.attach);
        if self.renting() { body["rent"] = json!(true); }
        self.conv.said(&text, self.attach.len());
        self.attach.clear();
        self.note = None;
        self.stick = true;
        cx.spawn(ID, "send", move |b| b.post("/api/chat", &body));
    }

    /// Your messages run on the rental in the slot.
    pub fn renting(&self) -> bool { self.head().is_none() && self.conv.rent_on && !self.conv.rented.is_empty() }

    /// "Rented GPU" under the message box. Off also takes back the last Hire it, so the next hire asks again.
    pub fn toggle_rent(&mut self, cx: &mut Ctx) {
        self.conv.rent_on = !self.conv.rent_on;
        if self.conv.rent_on { self.say(format!("Your next message goes to {}. A card asks you before anything is hired.", self.conv.rented), false); return; }
        self.say("Messages run on this computer again.", false);
        cx.spawn(ID, "rent-off", |b| b.post("/api/rent/forget", &json!({})));
    }

    fn load_rented(&self, cx: &Ctx) { cx.spawn(ID, "status", |b| b.get("/api/status")); }

    pub fn stop(&mut self, cx: &mut Ctx) { cx.spawn(ID, "stop", |b| b.post("/api/stop", &json!({}))); }

    /// Jobs, Stop after this step: the step running now finishes and keeps its result, then the answer comes.
    pub fn stop_after(&mut self, cx: &mut Ctx) { cx.spawn(ID, "stop-after", |b| b.post("/api/stop-after", &json!({}))); }

    /// Jobs, the job receipt's Undo: one file put back (or a file the job created moved to the backups folder).
    pub fn undo_receipt(&mut self, id: &str, cx: &mut Ctx) {
        let body = json!({ "id": id });
        cx.spawn(ID, format!("jobs-undo:{}", id), move |b| b.post("/api/jobs/undo", &body));
    }

    /// Answers a card: `how` is "yes", "no", "all", "today" or "pick:<choice>" (see CardState::answer_body).
    pub fn answer(&mut self, id: &str, how: &str, cx: &mut Ctx) {
        let Some(card) = self.conv.cards.get_mut(id) else { return };
        if card.answer.is_some() { return; }
        if card.is_offer() {
            // One press: the button goes at once, and the brain's answer says what happened.
            card.answer = Some("Working.".into());
            let (route, body) = (model::offer_route(&card.ev), json!({ "id": id, "yes": how == "yes" }));
            cx.spawn(ID, format!("offer:{id}"), move |b| b.post(route, &body));
            return;
        }
        let (body, words) = card.answer_body(how);
        card.answer = Some(words.clone());
        card.text.clear();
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
        self.conv.redo_on = v.get("chatRedo").and_then(|x| x.as_bool()) != Some(false);
        let jh = |k: &str| v.pointer(&format!("/jobHelps/{}", k)).and_then(|x| x.as_bool()) == Some(true);
        self.soft_stop = jh("softStop");
        self.file_links = jh("fileLinks");
        self.editor = v.pointer("/jobHelps/editor").and_then(|x| x.as_str()).unwrap_or("vscode").to_string();
        self.size = model::size_from(v);
        self.session_ctx = v.get("sessionCtx").filter(|x| x.is_object()).cloned().unwrap_or_else(|| json!({}));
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

fn agent() -> ureq::Agent { lightsmith_shell::lock::agent(Some(Duration::from_secs(5))) }

/// POST /api/speak: the WAV, or the brain's reason there is none (no voice set up).
fn speak(base: &str, body: &Value) -> Result<Vec<u8>, String> {
    let mut r = agent().post(&format!("{}/api/speak", base)).header("x-bob", "1").send_json(body)
        .map_err(|_| "Can't reach the brain. Check that it is running.".to_string())?;
    let ok = r.status().is_success();
    let bytes = r.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())?;
    if ok { return Ok(bytes); }
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Err(v.get("error").and_then(|e| e.as_str()).map(|e| format!("Couldn't read it aloud: {}", model::clean(e))).unwrap_or_else(|| "Couldn't read it aloud.".into()))
}

/// POST /api/transcribe: a 16 kHz mono WAV in, `{ text }` out.
fn transcribe(b: &Brain, wav: &[u8]) -> Result<Value, String> {
    let mut r = agent().post(&format!("{}/api/transcribe", b.base)).header("x-bob", "1").header("content-type", "audio/wav").send(wav)
        .map_err(|_| "Can't reach the brain. Check that it is running.".to_string())?;
    let ok = r.status().is_success();
    let v: Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if ok { Ok(v) } else { Err(format!("Couldn't transcribe: {}", v.get("error").and_then(|e| e.as_str()).unwrap_or("the speech service failed."))) }
}

/// Percent-encodes a query value.
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

/// POST /api/refs?kind=chat&name=: the image's bytes, with Lightsmith's header. A time limit on connecting only.
pub fn upload(b: &Brain, name: &str, bytes: &[u8]) -> Result<Value, String> {
    let agent: ureq::Agent = lightsmith_shell::lock::agent(Some(Duration::from_secs(5)));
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
    fn words(&self) -> &'static str { "conversation message ask new chat" }
    /// Every chat in the list, by title.
    fn finds(&self) -> Vec<Findable> {
        self.chats.iter().map(|c| Findable { label: c.title.clone(), kind: "Chat", words: if c.pinned { "pinned".into() } else { String::new() }, key: c.id.clone() }).collect()
    }
    fn open_found(&mut self, key: &str, cx: &mut Ctx) { self.close_list(); self.open_chat(key, cx); }
    fn slot(&self) -> Slot { Slot::Main }

    fn start(&mut self, cx: &mut Ctx) {
        cx.spawn(ID, "settings", |b| b.get("/api/settings"));
        self.load_extras(cx);
        self.load_rented(cx);
        self.load_chats(cx);
    }

    /// Back from Settings (or any page): read the chat's settings again, so "Show reasoning", "Plain status
    /// messages", "Try again, Edit and Delete" and Size apply at once, not after a restart.
    fn on_front(&mut self, cx: &mut Ctx) {
        self.close_list();
        cx.spawn(ID, "settings", |b| b.get("/api/settings"));
        self.load_extras(cx);
        self.load_rented(cx);
        self.load_heads(cx);
    }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        // Settings changed elsewhere (the brain says so): read them again.
        if ev.get("type").and_then(|x| x.as_str()) == Some("settings-changed") { cx.spawn(ID, "settings", |b| b.get("/api/settings")); }
        let t = ev.get("type").and_then(|x| x.as_str()).unwrap_or("");
        match t {
            "quick-connected" => {
                // Back after a gap: what was missed is in the saved chat.
                if !self.connected && self.opened && !self.conv.busy() { self.load_history(cx); }
                self.connected = true;
                self.load_chats(cx);
            }
            "quick-lost" => self.connected = false,
            "chat-heads" | "start" => self.load_heads(cx),
            // Another chat asked this head: its chat has two new messages.
            "head-talk" => { self.load_chats(cx); if ev["sessionId"].as_str() == Some(self.conv.session()) && !self.conv.busy() { self.load_history(cx); } }
            "status" => self.status_from(ev),
            // Deleted here or in another window.
            "chats-deleted" => { let ids = remove::ids_in(ev, "ids"); self.chats_gone(&ids, cx); }
            _ => {}
        }
        // "Read replies aloud": the answer this chat's turn settled on.
        if self.read_replies && t == "final" && ev.get("sessionId").and_then(|x| x.as_str()) == Some(self.conv.session()) {
            let text = ev.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
            self.read_aloud(&text, cx);
        }
        if self.conv.on_event(ev) { self.stick = true; }
        if t == "done" && ev.get("sessionId").is_some() { self.load_chats(cx); }
        if self.conv.reload && !self.conv.busy() { self.conv.reload = false; self.load_history(cx); }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        let Some(r) = self.extras_reply(r, cx) else { return };
        let Some(r) = self.remove_reply(r, cx) else { return };
        let tag = r.tag.as_str();
        match (tag, r.result) {
            ("settings", Ok(v)) => self.apply_settings(&v, cx),
            ("status", Ok(v)) => { self.conv.on_event(&json!({ "type": "rent", "action": "slot", "rental": v["rented"].as_str().unwrap_or("") })); }
            (t, res) if t.starts_with("offer:") => {
                let id = &t["offer:".len()..];
                let Some(card) = self.conv.cards.get_mut(id) else { return };
                match res.and_then(|v| model::offer_done(&card.ev, &v)) {
                    Ok(words) => card.answer = Some(words),
                    // It can be pressed again: nothing happened.
                    Err(e) => { card.answer = None; self.say(e, true); }
                }
            }
            ("heads", Ok(v)) => (self.heads, self.working) = model::parse_heads(&v),
            ("size", Ok(_)) => self.say("Size saved. It applies from the next message.", false),
            ("chats", Ok(v)) => {
                self.chats = model::parse_chats(&v);
                if !self.opened {
                    // The chat last talked in (pinned or not).
                    let first = self.chats.iter().max_by_key(|c| c.touched).map(|c| c.id.clone()).unwrap_or_else(|| "main".into());
                    self.open_chat(&first, cx);
                }
            }
            (t, Ok(v)) if t.starts_with("history:") => {
                if &t["history:".len()..] == self.conv.session() && !self.conv.busy() {
                    self.conv.load_history(&v);
                    self.stick = true;
                    // Indexes change with a reload: an edit or a delete in progress starts over.
                    self.editing = None;
                    self.confirm_delete = None;
                }
            }
            ("stop-after", Ok(v)) => {
                let ok = v.get("ok").and_then(|x| x.as_bool()) == Some(true);
                self.say(if ok { "Stopping after the step that is running now." } else { "Nothing to stop: no job with steps is running." }, false);
            }
            (t, res) if t.starts_with("jobs-undo:") => {
                let id = t["jobs-undo:".len()..].to_string();
                match res {
                    Ok(v) => { self.conv.undone.insert(id, if v.get("restored").and_then(|x| x.as_bool()) == Some(true) { "Put back".into() } else { "Moved to backups".into() }); }
                    Err(e) => self.say(e, true),
                }
            }
            ("send", Ok(v)) => { if let Some(q) = model::queued_line(&v) { self.say(q, false); } }
            (t, Ok(v)) if t.starts_with("redo:") => {
                // The changed chat first, then the message goes again.
                self.conv.load_history(&v["history"]);
                self.stick = true;
                let effort = Effort::from_key(&t["redo:".len()..]).unwrap_or(Effort::Low);
                let mut body = model::resend_body(self.conv.session(), &v["redo"], effort);
                if self.renting() { body["rent"] = json!(true); }
                cx.spawn(ID, "send", move |b| b.post("/api/chat", &body));
            }
            (t, Ok(v)) if t.starts_with("turn-changes:") => {
                if &t["turn-changes:".len()..] == self.conv.session() {
                    self.conv.undo_asks = v.get("asks").and_then(|a| a.as_array()).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                }
            }
            ("changed", Ok(_)) => { if !self.conv.busy() { self.load_history(cx); } }
            ("heard", Ok(v)) => {
                let text = v.get("text").and_then(|t| t.as_str()).unwrap_or("").trim().to_string();
                if text.is_empty() { self.say("Nothing was heard. Try again, closer to the microphone.", true); }
                else { self.note = None; self.input = text; self.send(cx); }
            }
            ("save-test", Ok(v)) => {
                let n = v.get("count").and_then(|c| c.as_u64()).unwrap_or(0);
                self.say(format!("Saved as a test. The Lab has {} saved test{}.", n, if n == 1 { "" } else { "s" }), false);
            }
            ("save-lesson", Ok(v)) => {
                let n = v.get("count").and_then(|c| c.as_u64()).unwrap_or(0);
                self.say(format!("Saved as a lesson. \"From my chats\" in the Lab has {} lesson{}.", n, if n == 1 { "" } else { "s" }), false);
            }
            (t, Ok(v)) if t.starts_with("answers:") => { if &t["answers:".len()..] == self.conv.session() { self.answers = Answers::from(&v); } }
            // An older brain has no such call: the picker stays hidden.
            (t, Err(_)) if t.starts_with("answers:") => self.answers = Answers::default(),
            ("answers-set", Ok(v)) => {
                let label = v.get("label").and_then(|x| x.as_str()).unwrap_or("Automatic");
                self.say(if self.answers.hat.is_empty() { "Automatic: the assistant answers, and hands a job to a specialist when one fits.".to_string() } else { format!("{label} answers in this chat from the next message.") }, false);
            }
            ("answers-set", Err(e)) => { self.say(e, true); self.load_answers(cx); }
            (t, res) if t.starts_with("walk-key:") => {
                let id = t["walk-key:".len()..].to_string();
                let Some(card) = self.conv.cards.get_mut(&id) else { return };
                let next = card.walk_saved(&res);
                self.walk_on(&id, next, cx);
            }
            (t, res) if t.starts_with("walk-run:") => {
                let mut it = t["walk-run:".len()..].splitn(2, ':');
                let n = it.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                if let Some(card) = self.conv.cards.get_mut(it.next().unwrap_or("")) { card.walk_ran(n, &res); }
            }
            ("undo", Ok(v)) => { let t = v.get("text").and_then(|x| x.as_str()).unwrap_or("Changes undone.").to_string(); self.say(model::clean(&t), false); self.load_history(cx); }
            (t, Err(_)) if t.starts_with("turn-changes:") => {}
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
            ("settings" | "chats" | "heads" | "status" | "rent-off", Err(_)) => {} // the rail already says the brain isn't connected
            (_, Err(e)) => self.say(e, true),
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) { view::show(self, ui, cx); }
}
