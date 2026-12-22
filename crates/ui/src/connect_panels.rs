// The settings panels for accounts and bots: Telegram, Discord (with its requests and moderation), Email account,
// Calendars, Web services and Check a password. They work as the panels in panels.rs do: nothing here calls the brain,
// each panel queues `Request`s and gets the answers back. A token or password typed here is sent once, to the brain on
// this computer, and the box is emptied; the brain never sends one back.
use crate::panels::{ago, dialog, get, ms_of, muted, post, refused, row, say, st, Request};
use crate::tokens::*;
use crate::widgets::{badge, button, divider, heading, switch, theme, Kind, Status};
use egui::{RichText, TextEdit, Ui};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};

/// How often an open bot panel reads the bot's state again, in seconds.
const POLL: f64 = 3.0;

/// What every panel here shares: its queue, its note, and a call held at a privacy card.
#[derive(Default)]
pub struct Desk {
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
    /// Calls sent and not answered, to send again once their privacy card is confirmed.
    sent: Vec<Request>,
    /// The call a privacy card stopped, and the cards.
    pub held: Option<(Request, Vec<Value>)>,
    polled: f64,
}

impl Desk {
    fn send(&mut self, r: Request) {
        if r.method == "POST" { self.note = (Status::Busy, "Working.".into()); }
        self.sent.retain(|s| s.what != r.what);
        self.sent.push(r.clone());
        self.out.push(r);
    }

    /// The answer's body, or None when it was refused or a privacy card stopped it (both are said).
    fn settle(&mut self, what: &str, r: Result<(u16, Value), String>) -> Option<Value> {
        let at = self.sent.iter().position(|s| s.what == what)?;
        let asked = self.sent.remove(at);
        if let Ok((428, b)) = &r {
            if let Some(cards) = b["privacy"].as_array() {
                self.held = Some((asked, cards.clone()));
                self.note = (Status::Warn, "Read the privacy card, then confirm.".into());
                return None;
            }
        }
        if let Some(e) = refused(&r) { self.note = (Status::Bad, e); return None; }
        if asked.method == "POST" { self.note = (Status::Ok, "Done.".into()); }
        r.ok().map(|x| x.1)
    }

    /// The privacy card's answer.
    pub fn confirm(&mut self, yes: bool) {
        let Some((mut r, cards)) = self.held.take() else { return };
        if !yes { self.note = (Status::Off, "Left off.".into()); return; }
        r.privacy_ok = cards.iter().filter_map(|c| c["id"].as_str()).collect::<Vec<_>>().join(",");
        self.send(r);
    }

    /// Reads each `(what, route)` again every few seconds while the panel is open and nothing is under way.
    fn poll(&mut self, ui: &Ui, reads: &[(&str, &str)]) {
        let now = ui.input(|i| i.time);
        if self.sent.is_empty() && now - self.polled >= POLL { self.polled = now; for (what, route) in reads { self.send(get(what, route)); } }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(POLL));
    }

    fn cards(&mut self, ui: &mut Ui) {
        say(ui, self.note.0, &self.note.1);
        let Some((_, cards)) = self.held.clone() else { return };
        let t = theme(ui);
        let mut answer = None;
        egui::Frame::new().stroke(egui::Stroke::new(1.0_f32, t.warning)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(egui::Margin::same(SPACE[2] as i8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("This sends data off this computer").color(t.text));
            for c in &cards {
                for (h, k) in [("What", "name"), ("Sends", "sends"), ("To", "to"), ("Who can see it", "sees")] {
                    if let Some(x) = c[k].as_str() { muted(ui, &format!("{}: {}", h, x)); }
                }
            }
            ui.horizontal(|ui| {
                if button(ui, Kind::Primary, None, "Turn on").clicked() { answer = Some(true); }
                if button(ui, Kind::Ghost, None, "Cancel").clicked() { answer = Some(false); }
            });
        });
        if let Some(a) = answer { self.confirm(a); }
    }
}

fn typed(ui: &mut Ui, v: &mut String, hint: &str) { ui.add(TextEdit::singleline(v).hint_text(hint).desired_width(240.0)); }
fn hidden(ui: &mut Ui, v: &mut String, hint: &str) { ui.add(TextEdit::singleline(v).password(true).hint_text(hint).desired_width(240.0)); }
fn on(v: &Value, k: &str) -> bool { v[k] == json!(true) }
fn list(v: &Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }
fn now_ms() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64) }

/// A box, a button beside it, and the text it takes: Some(text) when pressed with something typed.
fn entry(ui: &mut Ui, v: &mut String, hint: &str, secret: bool, go: &str) -> Option<String> {
    let mut out = None;
    ui.horizontal(|ui| {
        if secret { hidden(ui, v, hint) } else { typed(ui, v, hint) }
        if button(ui, Kind::Secondary, None, go).clicked() && !v.trim().is_empty() { out = Some(std::mem::take(v).trim().to_string()); }
    });
    out
}

/// A bot's status in words.
fn bot_state(v: &Value) -> (Status, String) {
    let bot = st(v, "botName");
    match v["status"].as_str().unwrap_or("") {
        "on" => (Status::Ok, if bot.is_empty() { "Connected".into() } else { format!("Connected as {}", bot) }),
        "starting" => (Status::Busy, "Connecting".into()),
        "retrying" => (Status::Warn, "Reconnecting".into()),
        "no token" => (Status::Warn, "No bot token yet".into()),
        "bad token" => (Status::Bad, "The bot token was refused. Paste a new one.".into()),
        "intents" => (Status::Bad, "Turn on Message Content Intent and Server Members Intent for the bot in the Discord Developer Portal.".into()),
        "too many servers" => (Status::Bad, "The bot is in too many servers.".into()),
        "" | "off" => (Status::Off, "Off".into()),
        x => (Status::Warn, x.into()),
    }
}

/// Which bot a pairing block is for, and where its calls go.
struct Bot { name: &'static str, route: &'static str, send_code: &'static str, owner_hint: &'static str, token_help: &'static str }
const TELEGRAM: Bot = Bot { name: "Telegram", route: "/api/telegram", send_code: "Open your bot in Telegram and send it this code", owner_hint: "User ID or @username",
    token_help: "In Telegram, open @BotFather, send /newbot and copy the token it gives you. Saving a token connects the bot." };
const DISCORD: Bot = Bot { name: "Discord", route: "/api/discord", send_code: "Send this code to your bot in a direct message on Discord", owner_hint: "User ID (digits)",
    token_help: "In the Discord Developer Portal, make an application, open Bot, and copy its token. Turn on Message Content Intent there, and Server Members Intent if you use moderation." };

#[derive(Default)]
struct Drafts { token: String, owner: String }

fn token_block(ui: &mut Ui, bot: &Bot, v: &Value, d: &mut Drafts, desk: &mut Desk) {
    heading(ui, "Bot token");
    muted(ui, bot.token_help);
    if let Some(t) = entry(ui, &mut d.token, if on(v, "tokenFound") { "Saved. Paste to replace" } else { "Paste the token" }, true, "Save token") { desk.send(post("bot", bot.route, json!({ "token": t }))); }
    if on(v, "tokenFound") && button(ui, Kind::Ghost, None, "Remove token").clicked() { desk.send(post("bot", bot.route, json!({ "token": "" }))); }
}

fn pair_block(ui: &mut Ui, bot: &Bot, v: &Value, d: &mut Drafts, desk: &mut Desk) {
    let t = theme(ui);
    heading(ui, "Your account");
    if on(v, "paired") {
        let who = [st(v, "ownerName"), st(v, "ownerUser")].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "your account".into());
        row(ui, &format!("Paired with {}", who), "Only this account can use the bot in direct messages.", |ui| { if button(ui, Kind::Secondary, None, "Forget account").clicked() { desk.send(post("bot", bot.route, json!({ "forget": true }))); } });
        return;
    }
    let code = st(v, "pairCode");
    if !code.is_empty() {
        muted(ui, &format!("{}. It works for 10 minutes.", bot.send_code));
        ui.horizontal(|ui| {
            ui.label(RichText::new(&code).size(TITLE).monospace().color(t.text));
            if button(ui, Kind::Ghost, None, "Copy").clicked() { ui.ctx().copy_text(code.clone()); }
        });
    } else if on(v, "pairLocked") {
        say(ui, Status::Warn, "Too many wrong codes were sent, so the code was withdrawn.");
    } else {
        muted(ui, &format!("Turn {} on to get a pairing code, or enter your account below.", bot.name));
    }
    ui.horizontal(|ui| { if button(ui, Kind::Secondary, None, "New code").clicked() { desk.send(post("bot", bot.route, json!({ "newCode": true }))); } });
    if let Some(o) = entry(ui, &mut d.owner, bot.owner_hint, false, "Use this account") { desk.send(post("bot", bot.route, json!({ "owner": o }))); }
}

/// A switch saved the moment it is pressed.
fn flip(ui: &mut Ui, desk: &mut Desk, route: &str, v: &Value, key: &str, label: &str, help: &str) {
    let mut x = on(v, key);
    row(ui, label, help, |ui| { if switch(ui, &mut x).changed() { desk.send(post("bot", route, json!({ key: x }))); } });
}

// ------------------------------------------------------------------------------------------------ Telegram

#[derive(Default)]
pub struct Telegram { pub view: Value, pub desk: Desk, d: Drafts }

impl Telegram {
    pub fn open() -> Self { let mut p = Telegram::default(); p.desk.send(get("telegram", "/api/telegram")); p }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) { if let Some(b) = self.desk.settle(what, r) { self.view = b; } }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "telegram", "Telegram", |ui| self.body(ui)) { self.desk.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        self.desk.cards(ui);
        self.desk.poll(ui, &[("telegram", TELEGRAM.route)]);
        if self.view.is_null() { return; }
        let v = self.view.clone();
        muted(ui, "Chat with Lightsmith from your phone through your own Telegram bot. Messages pass through Telegram, which can read them.");
        flip(ui, &mut self.desk, TELEGRAM.route, &v, "enabled", "Telegram", "Only the paired account gets an answer.");
        let (s, w) = bot_state(&v);
        badge(ui, s, &w);
        token_block(ui, &TELEGRAM, &v, &mut self.d, &mut self.desk);
        pair_block(ui, &TELEGRAM, &v, &mut self.d, &mut self.desk);
        heading(ui, "In the chat");
        flip(ui, &mut self.desk, TELEGRAM.route, &v, "approve", "Approvals", "Approval prompts get Allow and Deny buttons.");
        flip(ui, &mut self.desk, TELEGRAM.route, &v, "pictures", "Images", "Images made for the chat are sent as photos.");
    }
}

// ------------------------------------------------------------------------------------------------ Discord

#[derive(Default)]
pub struct Discord { pub view: Value, pub room: Value, pub desk: Desk, d: Drafts, channel: String, say: String, place: String }

impl Discord {
    pub fn open() -> Self {
        let mut p = Discord::default();
        p.desk.send(get("discord", "/api/discord"));
        p.desk.send(get("room", "/api/rooms/discord"));
        p
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        let gave = what == "say";
        match (self.desk.settle(what, r), what) {
            (Some(b), "room" | "say" | "request") => { self.room = b; if gave { self.say.clear(); } }
            (Some(b), _) => self.view = b,
            _ => {}
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "discord", "Discord", |ui| self.body(ui)) { self.desk.closed = true; } }

    fn channels(&self) -> Vec<String> { list(&self.view["channels"]).iter().filter_map(|x| x.as_str().map(str::to_string)).collect() }
    fn set_channels(&mut self, c: Vec<String>) { self.desk.send(post("bot", DISCORD.route, json!({ "channels": c }))); }

    pub fn body(&mut self, ui: &mut Ui) {
        self.desk.cards(ui);
        self.desk.poll(ui, &[("discord", DISCORD.route), ("room", "/api/rooms/discord")]);
        if self.view.is_null() { return; }
        let v = self.view.clone();
        muted(ui, "Your own Discord bot answers requests in the channels you list, and you in direct messages. Messages pass through Discord, which can read them.");
        flip(ui, &mut self.desk, DISCORD.route, &v, "enabled", "Discord", &format!("In a listed channel, a message that starts with \"{}\" is a request.", st(&v, "wake").trim_end_matches(['*', ' '])));
        let (s, w) = bot_state(&v);
        badge(ui, s, &w);
        token_block(ui, &DISCORD, &v, &mut self.d, &mut self.desk);
        self.channel_block(ui, &v);
        self.requests(ui, &v);
        heading(ui, "Direct messages");
        flip(ui, &mut self.desk, DISCORD.route, &v, "dmEnabled", "Direct messages", "Chat with the bot from your own Discord account.");
        if on(&v, "dmEnabled") {
            pair_block(ui, &DISCORD, &v, &mut self.d, &mut self.desk);
            flip(ui, &mut self.desk, DISCORD.route, &v, "dmApprove", "Approvals", "Approval prompts get Allow and Deny buttons.");
            flip(ui, &mut self.desk, DISCORD.route, &v, "dmPictures", "Images", "Images made for the chat are sent there.");
        }
        self.moderation(ui, &v["mod"]);
    }

    fn channel_block(&mut self, ui: &mut Ui, v: &Value) {
        heading(ui, "Channels");
        let ids = self.channels();
        if ids.is_empty() { muted(ui, "No channels yet. The bot ignores every channel that is not listed."); }
        let names = list(&self.room["channels"]);
        for id in &ids {
            let name = names.iter().find(|c| c["id"] == id.as_str()).map(|c| st(c, "name")).filter(|n| !n.is_empty()).map_or_else(|| id.clone(), |n| format!("#{}", n.trim_start_matches('#')));
            row(ui, &name, if name == *id { "" } else { id }, |ui| { if button(ui, Kind::Ghost, None, "Remove").clicked() { let c = ids.iter().filter(|x| *x != id).cloned().collect(); self.set_channels(c); } });
        }
        for u in list(&v["unlisted"]) {
            row(ui, &format!("#{}", st(&u, "name").trim_start_matches('#')), "Someone called the bot here, but the channel is not listed.", |ui| {
                if button(ui, Kind::Secondary, None, "Add").clicked() { let mut c = ids.clone(); c.push(st(&u, "id")); self.set_channels(c); }
            });
        }
        if let Some(id) = entry(ui, &mut self.channel, "Channel ID (digits)", false, "Add channel") { let mut c = ids.clone(); c.push(id); self.set_channels(c); }
    }

    fn requests(&mut self, ui: &mut Ui, v: &Value) {
        let t = theme(ui);
        heading(ui, "Requests");
        flip(ui, &mut self.desk, DISCORD.route, v, "autoAccept", "Accept requests automatically", "Off: each request waits here for your answer.");
        let lines = list(&self.room["lines"]);
        if lines.is_empty() { muted(ui, "No requests yet."); }
        let now = now_ms();
        for l in lines.iter().rev().take(30) {
            let place = st(l, "whereName");
            let who = match l["kind"].as_str().unwrap_or("") { "bob" => "Lightsmith".to_string(), "me" => "You".into(), _ => st(l, "name") };
            let mut head = vec![who];
            if !place.is_empty() { head.push(format!("#{}", place.trim_start_matches('#'))); }
            if l["kind"] == "ask" { head.push(st(l, "state")); }
            head.push(ago(&l["at"], now));
            muted(ui, &head.join(" · "));
            ui.label(RichText::new(st(l, "text")).color(t.text));
            if l["kind"] == "ask" && l["state"] == "waiting" {
                let id = st(l, "id");
                ui.horizontal(|ui| {
                    if button(ui, Kind::Primary, None, "Accept").clicked() { self.desk.send(post("request", "/api/rooms/discord", json!({ "id": id, "ok": true }))); }
                    if button(ui, Kind::Ghost, None, "Decline").clicked() { self.desk.send(post("request", "/api/rooms/discord", json!({ "id": id, "ok": false }))); }
                });
            }
            divider(ui);
        }
        if !lines.is_empty() && button(ui, Kind::Ghost, None, "Clear answered requests").clicked() { self.desk.send(post("request", "/api/rooms/discord", json!({ "clear": true }))); }
        let places = list(&self.room["channels"]);
        if on(&self.room, "connected") && !places.is_empty() {
            if !places.iter().any(|p| p["id"] == self.place.as_str()) { self.place = st(&places[0], "id"); }
            let label = |id: &str| places.iter().find(|p| p["id"] == id).map(|p| st(p, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string());
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("discord-say").selected_text(label(&self.place)).show_ui(ui, |ui| { for p in &places { let id = st(p, "id"); let l = label(&id); ui.selectable_value(&mut self.place, id, l); } });
                typed(ui, &mut self.say, "Post as the bot");
                // Kept in the box until Discord has it.
                if button(ui, Kind::Secondary, None, "Send").clicked() && !self.say.trim().is_empty() { self.desk.send(post("say", "/api/rooms/discord", json!({ "say": { "where": self.place, "text": self.say.trim() } }))); }
            });
        }
    }

    fn moderation(&mut self, ui: &mut Ui, m: &Value) {
        heading(ui, "Moderation");
        let mut x = on(m, "enabled");
        row(ui, "Moderation", "Limits, word lists and rules are under Moderation details in Connectors.", |ui| { if switch(ui, &mut x).changed() { self.desk.send(post("bot", DISCORD.route, json!({ "mod": { "enabled": x } }))); } });
        let (waiting, flags) = (list(&m["waiting"]), list(&m["flags"]));
        if !x && waiting.is_empty() && flags.is_empty() { return; }
        if waiting.is_empty() && flags.is_empty() { muted(ui, "Nothing waits for you."); }
        for p in &waiting {
            let act = if p["kind"] == "ban" { "Ban" } else { "Kick" };
            row(ui, &format!("{} {}", act, st(p, "name")), &format!("{}. In a one-hour timeout meanwhile.", st(p, "why")), |ui| {
                if button(ui, Kind::Ghost, None, "Leave").clicked() { self.desk.send(post("bot", DISCORD.route, json!({ "modAnswer": { "id": st(p, "id"), "ok": false } }))); }
                if button(ui, Kind::Danger, None, act).clicked() { self.desk.send(post("bot", DISCORD.route, json!({ "modAnswer": { "id": st(p, "id"), "ok": true } }))); }
            });
        }
        for f in &flags {
            row(ui, &format!("{}: {}", st(f, "name"), st(f, "text")), &st(f, "why"), |ui| {
                if button(ui, Kind::Ghost, None, "Keep").clicked() { self.desk.send(post("bot", DISCORD.route, json!({ "modFlag": { "id": st(f, "id"), "remove": false } }))); }
                if button(ui, Kind::Danger, None, "Delete message").clicked() { self.desk.send(post("bot", DISCORD.route, json!({ "modFlag": { "id": st(f, "id"), "remove": true } }))); }
            });
        }
        let log = list(&m["log"]);
        if !log.is_empty() {
            muted(ui, "Recent actions");
            let now = now_ms();
            for l in log.iter().take(10) { muted(ui, &format!("{} · {} · {}", st(l, "what"), st(l, "name"), if ms_of(&l["at"]).is_some() { ago(&l["at"], now) } else { String::new() })); }
        }
    }
}

// ------------------------------------------------------------------------------------------------ Email account

#[derive(Default, Clone, PartialEq)]
pub struct MailDraft { pub user: String, pub host: String, pub port: String, pub folder: String, pub send_host: String, pub send_port: String }

#[derive(Default)]
pub struct Email { pub view: Value, pub desk: Desk, pub draft: MailDraft, was: MailDraft, pub password: String }

/// The reading server for the well-known providers that take an app password.
pub fn imap_for(address: &str) -> Option<&'static str> {
    Some(match address.rsplit_once('@')?.1.trim().to_lowercase().as_str() {
        "gmail.com" | "googlemail.com" => "imap.gmail.com",
        "icloud.com" | "me.com" | "mac.com" => "imap.mail.me.com",
        d if d.starts_with("yahoo.") => "imap.mail.yahoo.com",
        "fastmail.com" | "fastmail.fm" => "imap.fastmail.com",
        "aol.com" => "imap.aol.com",
        d if d.starts_with("zoho.") => "imap.zoho.com",
        d if d.starts_with("gmx.") => "imap.gmx.com",
        _ => return None,
    })
}

impl Email {
    pub fn open() -> Self { let mut p = Email::default(); p.desk.send(get("email", "/api/email-account")); p }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        let Some(b) = self.desk.settle(what, r) else { return };
        if what == "read" { self.desk.send(get("email", "/api/email-account")); return; }
        if let Some(t) = b["test"].as_str() { self.desk.note = (if t.contains("didn't") { Status::Bad } else { Status::Ok }, t.into()); }
        // The sending server shows only when it was typed: otherwise it follows the reading server.
        let auto = on(&b, "sendAuto");
        self.was = MailDraft { user: st(&b, "user"), host: st(&b, "host"), port: st(&b, "port"), folder: st(&b, "folder"), send_host: if auto { String::new() } else { st(&b, "sendHost") }, send_port: if auto { String::new() } else { st(&b, "sendPort") } };
        self.draft = self.was.clone();
        self.view = b;
    }

    /// What Save sends: the details, and the password when one was typed.
    pub fn details(&mut self) -> Value {
        if self.draft.host.trim().is_empty() { if let Some(h) = imap_for(&self.draft.user) { self.draft.host = h.into(); } }
        let d = &self.draft;
        let port = |x: &str| x.trim().parse::<u16>().map_or(Value::Null, |n| json!(n));
        let mut b = json!({ "user": d.user.trim(), "host": d.host.trim(), "port": port(&d.port), "folder": d.folder.trim(), "sendHost": d.send_host.trim(), "sendPort": port(&d.send_port) });
        let p = std::mem::take(&mut self.password);
        if !p.trim().is_empty() { b["password"] = json!(p.trim()); }
        b
    }

    pub fn save(&mut self, test: Option<&str>) {
        let mut b = self.details();
        if b["user"] == "" || b["host"] == "" { self.desk.note = (Status::Bad, "Enter the email address and its reading server (IMAP).".into()); if let Some(p) = b["password"].as_str() { self.password = p.into(); } return; }
        if let Some(t) = test { b[t] = json!(true); }
        self.desk.send(post("email", "/api/email-account", b));
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "email", "Email account", |ui| self.body(ui)) { self.desk.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        self.desk.cards(ui);
        if self.view.is_null() { return; }
        let v = self.view.clone();
        muted(ui, "The account Lightsmith reads and organizes. It uses an app password, which you make in your email provider's security settings; your normal password usually does not work.");
        ui.add_space(SPACE[1]);
        row(ui, "Email address", "", |ui| typed(ui, &mut self.draft.user, "you@example.com"));
        row(ui, "App password", if on(&v, "passwordSaved") { "Saved, locked on this computer. Type one to replace it." } else { "Kept locked on this computer." }, |ui| hidden(ui, &mut self.password, ""));
        let guess = imap_for(&self.draft.user).unwrap_or("imap.example.com");
        row(ui, "Reading server (IMAP)", "Leave empty for Gmail, iCloud, Yahoo, Fastmail, AOL, Zoho and GMX.", |ui| typed(ui, &mut self.draft.host, guess));
        row(ui, "Reading port", "", |ui| typed(ui, &mut self.draft.port, "993"));
        row(ui, "Folder", "", |ui| typed(ui, &mut self.draft.folder, "INBOX"));
        row(ui, "Sending server (SMTP)", "Leave empty to use the one that goes with the reading server.", |ui| typed(ui, &mut self.draft.send_host, &st(&v, "sendHost")));
        row(ui, "Sending port", "", |ui| typed(ui, &mut self.draft.send_port, &st(&v, "sendPort")));
        ui.horizontal(|ui| {
            if button(ui, Kind::Primary, None, "Save").clicked() { self.save(None); }
            if button(ui, Kind::Secondary, None, "Save and test reading").clicked() { self.save(Some("testRead")); }
            if button(ui, Kind::Secondary, None, "Save and send a test").clicked() { self.save(Some("testSend")); }
        });
        muted(ui, "The test email goes only to the account itself.");
        if on(&v, "passwordSaved") && button(ui, Kind::Ghost, None, "Remove app password").clicked() { self.desk.send(post("email", "/api/email-account", json!({ "forgetPassword": true }))); }
        heading(ui, "In chats");
        let mut read = on(&v, "readOn");
        row(ui, "Read email", "The model can read this account's messages when you ask about them.", |ui| { if switch(ui, &mut read).changed() { self.desk.send(post("read", "/api/more-tools", json!({ "set": { "email": read } }))); } });
    }
}

// ------------------------------------------------------------------------------------------------ Calendars and web services

#[derive(Default)]
pub struct Calendars { pub view: Value, pub desk: Desk, pub name: String, pub link: String, pub file: String }

impl Calendars {
    pub fn open() -> Self { let mut p = Calendars::default(); p.desk.send(get("more", "/api/more-tools")); p }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        let Some(b) = self.desk.settle(what, r) else { return };
        if what == "add" { (self.name, self.link, self.file) = Default::default(); }
        if let Some(t) = b["test"].as_str() { self.desk.note = (if t.contains("didn't") { Status::Bad } else { Status::Ok }, t.into()); }
        self.view = b;
    }

    pub fn add(&mut self) {
        let (link, file) = (self.link.trim(), self.file.trim());
        if link.is_empty() == file.is_empty() { self.desk.note = (Status::Bad, "Enter either a link or a file.".into()); return; }
        let mut c = json!({ "name": if self.name.trim().is_empty() { "Calendar" } else { self.name.trim() } });
        if file.is_empty() { c["link"] = json!(link) } else { c["file"] = json!(file) }
        self.desk.send(post("add", "/api/more-tools", json!({ "addCalendar": c })));
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "calendars", "Calendars", |ui| self.body(ui)) { self.desk.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        self.desk.cards(ui);
        if self.view.is_null() { return; }
        let v = self.view.clone();
        muted(ui, "Calendars the model can read. Lightsmith never changes them.");
        let mut read = on(&v, "calendar");
        row(ui, "Read calendar", "The model can look up your events when you ask.", |ui| { if switch(ui, &mut read).changed() { self.desk.send(post("more", "/api/more-tools", json!({ "set": { "calendar": read } }))); } });
        heading(ui, "Your calendars");
        let cals = list(&v["calendars"]);
        if cals.is_empty() { muted(ui, "No calendars yet."); }
        for c in &cals {
            let what = if c["kind"] == "file" { st(c, "file") } else if on(c, "linkSaved") { "Link, locked on this computer".into() } else { "The link is missing. Remove the calendar and add it again.".into() };
            row(ui, &st(c, "name"), &what, |ui| {
                if button(ui, Kind::Ghost, None, "Remove").clicked() { self.desk.send(post("more", "/api/more-tools", json!({ "removeCalendar": st(c, "id") }))); }
                if button(ui, Kind::Secondary, None, "Test").clicked() { self.desk.send(post("more", "/api/more-tools", json!({ "testCalendar": st(c, "id") }))); }
            });
        }
        heading(ui, "Add a calendar");
        muted(ui, "In Google Calendar the link is under Settings, your calendar, Secret address in iCal format. Anyone with that link can read the calendar, so it is kept locked.");
        row(ui, "Name", "", |ui| typed(ui, &mut self.name, "Work"));
        row(ui, "Private link", "Starts with https:// or webcal://.", |ui| hidden(ui, &mut self.link, "https://"));
        row(ui, "Or a file", "The full path of an .ics file.", |ui| typed(ui, &mut self.file, ""));
        if button(ui, Kind::Primary, None, "Add calendar").clicked() { self.add(); }
    }
}

#[derive(Default)]
pub struct WebServices { pub view: Value, pub desk: Desk, pub name: String, pub base: String, pub header: String, pub prefix: String, pub key: String }

impl WebServices {
    pub fn open() -> Self { let mut p = WebServices { header: "Authorization".into(), prefix: "Bearer".into(), ..Default::default() }; p.desk.send(get("more", "/api/more-tools")); p }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        let Some(b) = self.desk.settle(what, r) else { return };
        if what == "add" { (self.name, self.base, self.key) = Default::default(); }
        self.view = b;
    }

    pub fn add(&mut self) {
        self.desk.send(post("add", "/api/more-tools", json!({ "addApi": { "name": self.name.trim(), "base": self.base.trim(), "header": self.header.trim(), "prefix": self.prefix.trim(), "key": self.key.trim() } })));
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "web-services", "Web services", |ui| self.body(ui)) { self.desk.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        self.desk.cards(ui);
        if self.view.is_null() { return; }
        let v = self.view.clone();
        muted(ui, "Web APIs the model can call by name. The model never sees the key.");
        let mut call = on(&v, "webApi");
        row(ui, "Call web APIs", "Requests go to the services listed here and nowhere else.", |ui| { if switch(ui, &mut call).changed() { self.desk.send(post("more", "/api/more-tools", json!({ "set": { "webApi": call } }))); } });
        heading(ui, "Your services");
        let apis = list(&v["apis"]);
        if apis.is_empty() { muted(ui, "No services yet."); }
        for a in &apis {
            row(ui, &st(a, "name"), &format!("{}{}", st(a, "base"), if on(a, "keySaved") { ", key saved" } else { ", no key" }), |ui| {
                if button(ui, Kind::Ghost, None, "Remove").clicked() { self.desk.send(post("more", "/api/more-tools", json!({ "removeApi": st(a, "id") }))); }
            });
        }
        heading(ui, "Add a service");
        row(ui, "Name", "Letters and digits.", |ui| typed(ui, &mut self.name, "weather"));
        row(ui, "Address", "", |ui| typed(ui, &mut self.base, "https://api.example.com"));
        row(ui, "API key", "Leave empty if it needs none. Kept locked on this computer.", |ui| hidden(ui, &mut self.key, ""));
        row(ui, "Key header", "", |ui| typed(ui, &mut self.header, "Authorization"));
        row(ui, "Text before the key", "", |ui| typed(ui, &mut self.prefix, "Bearer"));
        if button(ui, Kind::Primary, None, "Add service").clicked() { self.add(); }
    }
}

// ------------------------------------------------------------------------------------------------ Check a password

/// The password is hashed here and dropped at once. Only the first 5 characters of the hash go out; the rest is kept
/// to look for in the list that comes back.
#[derive(Default)]
pub struct PasswordCheck { pub view: Value, pub desk: Desk, pub password: String, rest: String, pub result: (Status, String) }

/// The SHA-1 of a password in capitals, as the public list of breached passwords writes it.
pub fn password_hash(p: &str) -> String { Sha1::digest(p.as_bytes()).iter().map(|b| format!("{:02X}", b)).collect() }

/// How many times the list has the hash that ends in `rest`. Padding lines count 0.
pub fn times_seen(range: &str, rest: &str) -> u64 {
    range.lines().filter_map(|l| l.trim().split_once(':')).find(|(h, _)| h.eq_ignore_ascii_case(rest)).and_then(|(_, n)| n.trim().parse().ok()).unwrap_or(0)
}

impl PasswordCheck {
    pub fn open() -> Self { let mut p = PasswordCheck::default(); p.desk.send(get("settings", "/api/settings")); p }

    /// Whether Security and privacy tools are on.
    pub fn allowed(&self) -> bool { on(&self.view["hands"], "enabled") && on(&self.view["hands"]["security"], "on") }

    pub fn check(&mut self) {
        let p = std::mem::take(&mut self.password);
        if p.is_empty() { return; }
        let h = password_hash(&p);
        self.rest = h[5..].into();
        self.result = Default::default();
        self.desk.send(post("pwned", "/api/hands/pwned", json!({ "prefix": &h[..5] })));
    }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        let rest = if what == "pwned" { std::mem::take(&mut self.rest) } else { String::new() };
        let Some(b) = self.desk.settle(what, r) else { return };
        match what {
            "settings" => self.view = b,
            "pwned" => {
                self.desk.note = Default::default();
                self.result = match times_seen(b["range"].as_str().unwrap_or(""), &rest) {
                    0 => (Status::Ok, "Not in any known breach. That does not make it strong; use it for one account only.".into()),
                    n => (Status::Bad, format!("Seen {} time{} in known breaches. Stop using it, and change it wherever you did.", crate::panels::thousands(&n.to_string()), if n == 1 { "" } else { "s" })),
                };
            }
            _ => self.desk.send(get("settings", "/api/settings")),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "password-check", "Check a password", |ui| self.body(ui)) { self.password.clear(); self.desk.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        self.desk.cards(ui);
        if self.view.is_null() { return; }
        muted(ui, "Finds out whether a password has turned up in a known breach. The password is hashed here and never leaves this window. Only the first 5 characters of the hash go to Have I Been Pwned (haveibeenpwned.com) when you press Check. Nothing is saved.");
        ui.add_space(SPACE[1]);
        if !self.allowed() {
            row(ui, "Security and privacy tools are off", "The check is part of them.", |ui| { if button(ui, Kind::Secondary, None, "Turn on").clicked() { self.desk.send(post("on", "/api/hands/settings", json!({ "enabled": true, "security": { "on": true } }))); } });
            return;
        }
        ui.horizontal(|ui| {
            let r = ui.add(TextEdit::singleline(&mut self.password).password(true).desired_width(240.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if button(ui, Kind::Primary, None, "Check").clicked() || enter { self.check(); }
        });
        say(ui, self.result.0, &self.result.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_privacy_card_holds_the_call_until_it_is_confirmed() {
        let mut p = Telegram::open();
        p.desk.out.clear();
        p.answer("telegram", Ok((200, json!({ "enabled": false }))));
        p.desk.send(post("bot", "/api/telegram", json!({ "enabled": true })));
        p.answer("bot", Ok((428, json!({ "privacy": [{ "id": "telegram", "sends": "Your chat" }] }))));
        assert!(p.desk.held.is_some());
        p.desk.out.clear();
        p.desk.confirm(true);
        assert_eq!((p.desk.out[0].body.clone(), p.desk.out[0].privacy_ok.as_str()), (json!({ "enabled": true }), "telegram"));
        p.answer("bot", Ok((200, json!({ "enabled": true, "pairCode": "123456" }))));
        assert_eq!(p.view["pairCode"], "123456");
        // An answer meant for another panel changes nothing.
        p.answer("discord", Ok((200, json!({ "wake": "x" }))));
        assert_eq!(p.view["pairCode"], "123456");
    }

    #[test]
    fn a_message_stays_in_the_box_until_discord_has_it() {
        let mut p = Discord::open();
        p.say = "hello".into();
        p.desk.send(post("say", "/api/rooms/discord", json!({})));
        p.answer("say", Ok((409, json!({ "error": "The bot is not connected." }))));
        assert_eq!((p.say.as_str(), p.desk.note.0), ("hello", Status::Bad));
        p.desk.send(post("say", "/api/rooms/discord", json!({})));
        p.answer("say", Ok((200, json!({ "lines": [] }))));
        assert_eq!(p.say, "");
    }

    #[test]
    fn an_email_account_needs_only_an_address_and_a_password_for_known_providers() {
        let mut p = Email::open();
        p.answer("email", Ok((200, json!({ "user": "", "host": "", "port": 993, "folder": "INBOX", "sendHost": "", "sendPort": 465, "sendAuto": true }))));
        p.desk.out.clear();
        p.save(None);
        assert!(p.desk.out.is_empty(), "nothing is sent without an address");
        (p.draft.user, p.password) = ("pat@gmail.com".into(), "abcd efgh".into());
        p.save(Some("testRead"));
        let b = p.desk.out[0].body.clone();
        assert_eq!((b["host"].as_str(), b["password"].as_str(), b["testRead"].as_bool(), b["sendHost"].as_str()), (Some("imap.gmail.com"), Some("abcd efgh"), Some(true), Some("")));
        assert_eq!(p.password, "", "the box is emptied");
        assert_eq!(imap_for("pat@example.org"), None);
    }

    #[test]
    fn a_calendar_is_a_link_or_a_file_and_a_refusal_keeps_what_was_typed() {
        let mut p = Calendars::open();
        p.desk.out.clear();
        p.add();
        assert!(p.desk.out.is_empty());
        p.link = "https://example.org/a.ics".into();
        p.add();
        assert_eq!(p.desk.out[0].body, json!({ "addCalendar": { "name": "Calendar", "link": "https://example.org/a.ics" } }));
        p.answer("add", Ok((400, json!({ "error": "Up to 8 calendars." }))));
        assert!(!p.link.is_empty());
        p.add();
        p.answer("add", Ok((200, json!({ "calendars": [] }))));
        assert!(p.link.is_empty());
    }

    #[test]
    fn only_the_start_of_the_hash_goes_out() {
        let mut p = PasswordCheck::open();
        p.answer("settings", Ok((200, json!({ "hands": { "enabled": true, "security": { "on": true } } }))));
        assert!(p.allowed());
        p.desk.out.clear();
        p.password = "password".into();
        p.check();
        // SHA-1 of "password" is 5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8.
        assert_eq!((p.desk.out[0].body.clone(), p.password.as_str()), (json!({ "prefix": "5BAA6" }), ""));
        p.answer("pwned", Ok((200, json!({ "range": "0018A45C4D1DEF81644B54AB7F969B88D65:0\r\n1E4C9B93F3F0682250B6CF8331B7EE68FD8:12345\r\n" }))));
        assert_eq!(p.result, (Status::Bad, "Seen 12,345 times in known breaches. Stop using it, and change it wherever you did.".into()));
        p.password = "x".into();
        p.check();
        p.answer("pwned", Ok((200, json!({ "range": "" }))));
        assert_eq!(p.result.0, Status::Ok);
    }
}
