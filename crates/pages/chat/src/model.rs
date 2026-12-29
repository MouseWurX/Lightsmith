// The chat page's state, with no drawing, so every part of it is tested on a fake event stream (cargo test).
//
// The messages themselves come from bob_talk::chat::Chat, the same model quick view and the terminal use. This file
// adds what the full page needs on top of it: the chat list, saved history with its reasoning, the reasoning panel
// for each turn ("Show reasoning", Bob's thinking bubble), the full detail of approval cards, Effort and attachments.
use bob_talk::chat::{Chat, Kind, Msg};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(|x| x.as_str()).unwrap_or("") }

/// No emoji (the same rule as bob_talk::chat): picture emoji and the marks that build them are left out.
pub fn clean(t: &str) -> String { t.chars().filter(|c| !matches!(*c as u32, 0x1F000..=0x1FAFF | 0xFE0E | 0xFE0F | 0x200D)).collect() }

// ---------- The chat list (/api/chats) ----------

#[derive(Clone, Debug, PartialEq)]
pub struct ChatInfo {
    pub id: String,
    pub title: String,
    pub messages: u64,
    /// Last change, in ms since 1970.
    pub touched: u64,
    pub pinned: bool,
}

/// `{ chats: [{ id, title, messages, lastTouched, pinned }] }`, pinned first, then newest first (the brain sorts it
/// so already; this keeps the order if it ever doesn't).
pub fn parse_chats(v: &Value) -> Vec<ChatInfo> {
    let mut out: Vec<ChatInfo> = v.get("chats").and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| {
        let id = s(c, "id");
        if id.is_empty() { return None; }
        let title = clean(s(c, "title").trim());
        Some(ChatInfo {
            id: id.into(),
            title: if title.is_empty() { "Untitled chat".into() } else { title },
            messages: c.get("messages").and_then(|x| x.as_u64()).unwrap_or(0),
            touched: c.get("lastTouched").and_then(|x| x.as_u64()).unwrap_or(0),
            pinned: c.get("pinned").and_then(|x| x.as_bool()).unwrap_or(false),
        })
    }).collect();
    out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.touched.cmp(&a.touched)));
    out
}

/// A company's chat head (Claude, OpenAI or Gemini on the user's own key): its own chat, above the list.
#[derive(Clone, Debug, PartialEq)]
pub struct HeadInfo {
    pub session: String,
    pub name: String,
    /// The model it runs, or what it needs first.
    pub detail: String,
    /// What it costs so far this month, for the hover text.
    pub tip: String,
    pub ready: bool,
}

/// GET /api/chat-heads: the heads that are on, and the chats with a job running or waiting.
pub fn parse_heads(v: &Value) -> (Vec<HeadInfo>, Vec<String>) {
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let heads = list("heads").iter().filter(|h| h["on"] == true).map(|h| {
        let ready = h["ready"] == true;
        let spent = list("services").iter().find(|x| x["id"] == h["service"]).and_then(|x| x["spent"].as_f64().map(|n| format!(" About ${n:.2} of ${} spent this month.", x["limit"]))).unwrap_or_default();
        HeadInfo { session: s(h, "session").into(), name: s(h, "name").into(), detail: if ready { s(h, "model").into() } else { "Add its key in Settings, Chat heads".into() }, tip: format!("{}{spent}", s(h, "what")), ready }
    }).collect();
    let mut busy: Vec<String> = Vec::new();
    for (k, id) in [("heads", "session"), ("mine", "id")] { busy.extend(list(k).iter().filter(|x| x["busy"] == true).map(|x| s(x, id).to_string())); }
    (heads, busy)
}

/// The chats whose title contains every word typed (any case).
pub fn filter_chats<'a>(list: &'a [ChatInfo], q: &str) -> Vec<&'a ChatInfo> {
    let words: Vec<String> = q.split_whitespace().map(|w| w.to_lowercase()).collect();
    list.iter().filter(|c| { let t = c.title.to_lowercase(); words.iter().all(|w| t.contains(w.as_str())) }).collect()
}

/// "Just now", "5 min ago", "3 h ago", "Yesterday", "4 days ago", "12 weeks ago".
pub fn ago(now_ms: u64, then_ms: u64) -> String {
    if then_ms == 0 { return String::new(); }
    let m = now_ms.saturating_sub(then_ms) / 60_000;
    match m {
        0 => "Just now".into(),
        1..=59 => format!("{} min ago", m),
        60..=1439 => format!("{} h ago", m / 60),
        1440..=2879 => "Yesterday".into(),
        2880..=20159 => format!("{} days ago", m / 1440),
        20160..=524159 => format!("{} weeks ago", m / 10080),
        _ => { let y = m / 525600; if y <= 1 { "A year ago".into() } else { format!("{} years ago", y) } }
    }
}

/// A new chat's id, as Bob's page makes them ("chat-" and the time in ms).
pub fn new_chat_id(now_ms: u64) -> String { format!("chat-{}", now_ms) }

// ---------- Chat memory: the meter and Size ----------

/// How full the chat memory was on the last reply: tokens the brain held, of the memory it was loaded with (the
/// brain's chat-fill event, and `fill` on a saved answer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill { pub used: u64, pub ctx: u64 }

impl Fill {
    /// `{ used, ctx }`, when ctx is above 0.
    pub fn from(v: &Value) -> Option<Fill> {
        let ctx = v.get("ctx").and_then(|x| x.as_u64()).filter(|c| *c > 0)?;
        Some(Fill { used: v.get("used").and_then(|x| x.as_u64()).unwrap_or(0).min(ctx), ctx })
    }
    /// 0 to 1.
    pub fn share(self) -> f32 { self.used as f32 / self.ctx as f32 }
    /// "Chat memory: 12K of 32K (38%)".
    pub fn text(self) -> String { format!("Chat memory: {} of {} ({}%)", tokens_text(self.used), tokens_text(self.ctx), (self.share() * 100.0).round() as u64) }
}

/// The last reply's speed (the brain's reply-speed event, and `speed` on a saved answer; crates/brain/src/agent/speed.rs).
/// Every number is None when the engine, the model or the cloud service didn't report it: shown as "not reported",
/// never as 0.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Speed {
    pub write_tps: Option<f64>,
    pub read_tps: Option<f64>,
    pub wrote: Option<u64>,
    pub read: Option<u64>,
    pub cached: Option<u64>,
    pub cache_pct: Option<f64>,
    pub drafted: Option<u64>,
    pub accepted: Option<u64>,
    pub accept_pct: Option<f64>,
    pub first_token_ms: Option<f64>,
    pub overhead_ms: Option<f64>,
    pub wall_ms: f64,
    pub requests: u64,
    /// Requests the engine reported its own numbers for.
    pub reported: u64,
    /// Each request: (model, read tokens a second, written tokens a second, cache share).
    pub each: Vec<(String, Option<f64>, Option<f64>, Option<f64>)>,
}

fn f(v: &Value, k: &str) -> Option<f64> { v.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite()) }
fn u(v: &Value, k: &str) -> Option<u64> { v.get(k).and_then(|x| x.as_u64()) }

/// 1234567 as "1,234,567".
pub fn grouped(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 { out.push(','); }
        out.push(c);
    }
    out
}

/// A rate: "52.3" below 100, whole numbers above ("2,140").
fn rate_text(x: f64) -> String { if x < 100.0 { format!("{:.1}", x) } else { grouped(x.round() as u64) } }

/// Milliseconds as "0.42 s", "12.4 s", "2 min 5 s".
pub fn secs_text(ms: f64) -> String {
    let s = ms / 1000.0;
    if s < 10.0 { format!("{:.2} s", s) } else if s < 60.0 { format!("{:.1} s", s) } else { format!("{} min {} s", (s / 60.0).floor() as u64, (s % 60.0).floor() as u64) }
}

impl Speed {
    /// `{ total: {...}, requests: [...] }`, when it has a total.
    pub fn from(v: &Value) -> Option<Speed> {
        let t = v.get("total").filter(|t| t.is_object())?;
        let each = v.get("requests").and_then(|r| r.as_array()).into_iter().flatten()
            .map(|r| (s(r, "model").to_string(), f(r, "readTps"), f(r, "writeTps"), f(r, "cachePct"))).collect();
        Some(Speed {
            write_tps: f(t, "writeTps"), read_tps: f(t, "readTps"), wrote: u(t, "wroteTokens"), read: u(t, "readTokens"),
            cached: u(t, "cachedTokens"), cache_pct: f(t, "cachePct"), drafted: u(t, "drafted"), accepted: u(t, "accepted"),
            accept_pct: f(t, "acceptPct"), first_token_ms: f(t, "firstTokenMs"), overhead_ms: f(t, "overheadMs"),
            wall_ms: f(t, "wallMs").unwrap_or(0.0), requests: u(t, "requests").unwrap_or(0), reported: u(t, "reported").unwrap_or(0), each,
        })
    }

    /// The header's short reading: the writing speed, or the reply's time when the engine gave no speed.
    pub fn label(&self) -> String {
        match self.write_tps { Some(w) => format!("{} tok/s", rate_text(w)), None => secs_text(self.wall_ms) }
    }

    /// Every number, one per line, for the tooltip.
    pub fn detail(&self) -> String {
        let nr = "not reported";
        let mut l = vec!["Last reply speed".to_string()];
        l.push(match self.write_tps {
            Some(w) => format!("Generation: {} tok/s{}", rate_text(w), self.wrote.map(|n| format!(" ({} tokens)", grouped(n))).unwrap_or_default()),
            None => format!("Generation: {}", nr),
        });
        l.push(match (self.read_tps, self.read) {
            (Some(r), n) => format!("Prompt processing: {} tok/s{}", rate_text(r), n.map(|n| format!(" ({} new tokens)", grouped(n))).unwrap_or_default()),
            (None, Some(0)) => "Prompt processing: nothing new to read".into(),
            _ => format!("Prompt processing: {}", nr),
        });
        l.push(match (self.cached, self.cache_pct) {
            (Some(c), Some(p)) => format!("Prompt cache: {} tokens reused ({:.0}%)", grouped(c), p),
            (Some(c), None) => format!("Prompt cache: {} tokens reused", grouped(c)),
            _ => format!("Prompt cache: {}", nr),
        });
        l.push(match self.first_token_ms { Some(m) => format!("Time to first token: {}", secs_text(m)), None => format!("Time to first token: {}", nr) });
        if let (Some(p), Some(d)) = (self.accept_pct, self.drafted) {
            l.push(format!("Speculative tokens accepted: {:.0}% ({} of {})", p, grouped(self.accepted.unwrap_or(0)), grouped(d)));
        }
        if let Some(o) = self.overhead_ms { l.push(format!("Time outside the engine: {}", secs_text(o))); }
        l.push(format!("Total: {} over {} request{}", secs_text(self.wall_ms), self.requests, if self.requests == 1 { "" } else { "s" }));
        if self.reported < self.requests {
            l.push(format!("The engine reported its own numbers for {} of {} requests; the rest show the app's own timing only.", self.reported, self.requests));
        }
        if self.each.len() > 1 {
            for (i, (m, r, w, c)) in self.each.iter().enumerate() {
                let o = |x: &Option<f64>| x.map(rate_text).unwrap_or_else(|| "-".into());
                l.push(format!("{}. {}: prompt {} tok/s, generation {} tok/s, cache {}", i + 1, m, o(r), o(w), c.map(|c| format!("{:.0}%", c)).unwrap_or_else(|| "-".into())));
            }
        }
        l.join("\n")
    }
}

/// The Size choices (sessionCtx.normal), in tokens: the ones the brain accepts.
pub const SIZES: [u64; 6] = [8192, 16384, 32768, 65536, 131072, 262144];

/// What a chat memory meter's tooltip says: what happens when it fills.
pub const MEMORY_TIP: &str = "How much of the chat memory the last reply used. When it fills, the oldest messages leave the memory in one batch, so the chat carries on. Raise Size to keep more.";

/// What the Size picker's tooltip says.
pub const SIZE_TIP: &str = "How much of the chat the model can hold at once. Bigger sizes use more graphics memory and load more slowly. A change applies from the next message.";

/// Tokens as people read them: "900", "12K", "256K", "1M".
pub fn tokens_text(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=999_999 => format!("{}K", (n + 512) / 1024),
        _ => format!("{}M", (n + 524_288) / 1_048_576),
    }
}

/// The Size picker's own words, short enough for the composer row: "Size: 32K", or "Size: Auto".
pub fn size_label(size: Option<u64>) -> String {
    match size {
        Some(n) => format!("Size: {}", tokens_text(n)),
        None => "Size: Auto".into(),
    }
}

/// The Size picker's tooltip: what Size is, and the size in use when Lightsmith picks it.
pub fn size_tip(size: Option<u64>, fill: Option<Fill>) -> String {
    match (size, fill) {
        (None, Some(f)) => format!("{} Automatic: Lightsmith picks the size ({} now).", SIZE_TIP, tokens_text(f.ctx)),
        (None, None) => format!("{} Automatic: Lightsmith picks the size.", SIZE_TIP),
        _ => SIZE_TIP.to_string(),
    }
}

/// POST /api/settings for a new Size: the whole sessionCtx (the brain keeps only what is sent), with the main
/// chat's size changed. None goes back to Automatic.
pub fn size_body(session_ctx: &Value, size: Option<u64>) -> Value {
    let mut sc = session_ctx.as_object().cloned().unwrap_or_default();
    match size {
        Some(n) => { sc.insert("normal".into(), json!(n)); }
        None => { sc.remove("normal"); }
    }
    json!({ "sessionCtx": sc })
}

/// The Size set for the main chat in /api/settings, when it is one of the choices.
pub fn size_from(settings: &Value) -> Option<u64> {
    settings.pointer("/sessionCtx/normal").and_then(|x| x.as_u64()).filter(|n| SIZES.contains(n))
}

// ---------- Effort ----------

/// The four Effort levels. Higher Effort runs more workflow (planning, review).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort { Low, Medium, High, Max }

impl Effort {
    pub const ALL: [Effort; 4] = [Effort::Low, Effort::Medium, Effort::High, Effort::Max];
    /// What the brain takes in /api/chat (Max is still "extreme" there).
    pub fn key(self) -> &'static str { match self { Effort::Low => "low", Effort::Medium => "medium", Effort::High => "high", Effort::Max => "extreme" } }
    pub fn from_key(k: &str) -> Option<Effort> { Effort::ALL.into_iter().find(|e| e.key() == k) }
    pub fn name(self) -> &'static str { match self { Effort::Low => "Low", Effort::Medium => "Medium", Effort::High => "High", Effort::Max => "Max" } }
    pub fn latin(self) -> &'static str { match self { Effort::Low => "Minimus", Effort::Medium => "Medius", Effort::High => "Magnus", Effort::Max => "Maximus" } }
    /// "High · Magnus".
    pub fn label(self) -> String { format!("{} · {}", self.name(), self.latin()) }
    /// High and Max are still being tuned (the workflow search); they work, and Medium is recommended meanwhile.
    pub fn tuning(self) -> bool { matches!(self, Effort::High | Effort::Max) }
    /// One sentence on what the level does. `solo`: "Effort on one model" is on, so the levels change how the default
    /// model works instead of which models run.
    pub fn hint(self, solo: bool) -> &'static str {
        match (self, solo) {
            (Effort::Low, false) => "Answers directly with the default model. Nothing extra loads.",
            (Effort::Medium, false) => "A larger model works on the request. No second check.",
            (Effort::High, false) => "A larger model drafts the answer, then the review model checks it. Slower.",
            (Effort::Max, false) => "Like High, and for code the review model also checks the research and the plan. Slowest.",
            (Effort::Low, true) => "Answers directly, without a planning step. Fastest.",
            (Effort::Medium, true) => "Plans first, then carries out the steps.",
            (Effort::High, true) => "Plans, carries out the steps, then reviews the work and improves it until the review is satisfied.",
            (Effort::Max, true) => "Plans, checks the plan, does each part on its own, then reviews the whole. Slowest.",
        }
    }
    /// The tooltip: the hint, with the tuning note first where it applies.
    pub fn tip(self, solo: bool) -> String {
        if self.tuning() { format!("In tuning: Medium is recommended for now. {}", self.hint(solo)) } else { self.hint(solo).to_string() }
    }
}

pub const GAMING_HINT: &str = "Gaming mode keeps the GPU free, so Effort stays on Low.";

// ---------- Attachments ----------

pub const MAX_ATTACH: usize = 4;
pub const MAX_ATTACH_BYTES: usize = 15_000_000;

/// An image picked for the next message, once the brain has stored it (/api/refs).
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment { pub id: String, pub name: String, pub bytes: usize }

/// Whether a file can be attached: PNG, JPEG or WebP, up to 15 MB, up to four per message. The reason when not.
pub fn check_attach(name: &str, bytes: usize, already: usize) -> Result<(), String> {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    if !["png", "jpg", "jpeg", "webp"].contains(&ext.as_str()) || !name.contains('.') { return Err(format!("{} is not a PNG, JPEG or WebP image.", name)); }
    if bytes > MAX_ATTACH_BYTES { return Err(format!("{} is larger than 15 MB.", name)); }
    if already >= MAX_ATTACH { return Err("You can attach up to 4 images per message.".into()); }
    Ok(())
}

/// "2.4 MB", "830 KB".
pub fn size_text(bytes: usize) -> String {
    if bytes >= 1_000_000 { format!("{:.1} MB", bytes as f64 / 1e6) } else { format!("{} KB", (bytes + 999) / 1000) }
}

/// The body of POST /api/chat.
pub fn chat_body(session: &str, text: &str, effort: Effort, attach: &[Attachment]) -> Value {
    let mut b = json!({ "sessionId": session, "text": text, "effort": effort.key() });
    if !attach.is_empty() { b["refs"] = json!(attach.iter().map(|a| a.id.clone()).collect::<Vec<_>>()); }
    b
}

/// The line under the box after a send: "Queued, 2 ahead." or nothing.
pub fn queued_line(reply: &Value) -> Option<String> {
    match reply.get("ahead").and_then(|a| a.as_u64()) { Some(n) if n > 0 => Some(format!("Queued, {} ahead.", n)), _ => None }
}

// ---------- Voice ----------

/// The words of a reply as they're read aloud: code blocks are left out (said as "Code omitted."), and markdown
/// marks, link addresses and list bullets go.
pub fn speak_text(md: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in md.lines() {
        let l = line.trim();
        if l.starts_with("```") { if !in_code { out.push_str("Code omitted.\n"); } in_code = !in_code; continue; }
        if in_code || l.is_empty() { continue; }
        let l = l.trim_start_matches(['#', '>', ' ']).trim_start_matches("- ").trim_start_matches("* ");
        // [words](address) says only the words.
        let mut t = String::new();
        let mut rest = l;
        while let Some(a) = rest.find("](") {
            let Some(b) = rest[a..].find(')') else { break };
            t.push_str(&rest[..a]);
            rest = &rest[a + b + 1..];
        }
        t.push_str(rest);
        let t: String = t.chars().filter(|c| !matches!(c, '*' | '_' | '`' | '[' | '|')).collect();
        out.push_str(t.trim());
        out.push('\n');
    }
    clean(out.trim())
}

/// The body of POST /api/speak.
pub fn speak_body(text: &str) -> Value { json!({ "text": speak_text(text) }) }

// ---------- The reasoning panel (one per turn) ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind { Step, Draft, Note, Fix, Wait, Thought }

/// How much of one stretch of reasoning a row keeps: the newest part, so a long think stays light (Bob keeps 20,000).
pub const THOUGHT_KEEP: usize = 20_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    pub text: String,
    /// A Wait row once answered: allowed or not.
    pub answered: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct Think {
    pub rows: Vec<Row>,
    /// Shown while the reply is written, then folded with its summary line. False for saved chats.
    pub live: bool,
    pub started: Option<Instant>,
    pub took: Option<Duration>,
    pub done: bool,
    /// The answer the brain picked ('final'). Without one, the answer is everything written ('all').
    pub final_text: Option<String>,
    pub all: String,
    /// Cards waiting in this turn, and whether one ever waited.
    pub needs: u32,
    pub needed: bool,
    /// The turn's record of steps ('steps', or `steps` in a saved answer).
    pub trace: Vec<Value>,
    /// The panel is open (the person pressed its head).
    pub open: bool,
    /// A think-start came: the next reasoning starts a row of its own (a new reply, or the review model).
    pub new_thought: bool,
}

/// Lines for the panel head while a reply is written: precise, no jokes. Plain mode uses the first only.
pub const WORK_LINES: [&str; 6] = ["Working", "Reading the request", "Checking notes and context", "Working through the steps", "Checking the result", "Preparing the answer"];
pub const WORK_LINE_MS: u128 = 4000;

/// "45s", "2m 10s", "1h 3m".
pub fn took_text(d: Duration) -> String {
    let s = d.as_secs_f64().round() as u64;
    if s < 60 { return format!("{}s", s); }
    let (m, h) = (s / 60, s / 3600);
    if h > 0 { format!("{}h {}m", h, m % 60) } else { format!("{}m {}s", m, s % 60) }
}

impl Think {
    fn live() -> Self { Think { live: true, started: Some(Instant::now()), ..Default::default() } }

    fn row(&mut self, kind: RowKind, text: &str) { self.rows.push(Row { kind, text: clean(text), answered: None }); }

    fn draft(&mut self, t: &str) {
        match self.rows.last_mut() { Some(r) if r.kind == RowKind::Draft => r.text.push_str(&clean(t)), _ => self.row(RowKind::Draft, t) }
    }

    /// The model's reasoning as it streams: one growing row per stretch, kept apart from the answer and from the
    /// steps (it is not a step).
    fn thought(&mut self, t: &str) {
        if t.is_empty() { return; }
        match self.rows.last_mut() {
            Some(r) if r.kind == RowKind::Thought && !self.new_thought => r.text.push_str(t),
            _ => self.rows.push(Row { kind: RowKind::Thought, text: t.to_string(), answered: None }),
        }
        self.new_thought = false;
        if let Some(r) = self.rows.last_mut() {
            let n = r.text.chars().count();
            if n > THOUGHT_KEEP { r.text = r.text.chars().skip(n - THOUGHT_KEEP).collect(); }
        }
    }

    /// Reasoning is the last thing that came in (the head says Thinking).
    pub fn thinking(&self) -> bool { !self.done && self.rows.last().is_some_and(|r| r.kind == RowKind::Thought) }

    fn undo(&mut self, n: Option<usize>) {
        let cut = |s: &mut String| { match n { Some(n) => { let keep = s.chars().count().saturating_sub(n); *s = s.chars().take(keep).collect(); } None => s.clear() } };
        cut(&mut self.all);
        if let Some(r) = self.rows.last_mut().filter(|r| r.kind == RowKind::Draft) { cut(&mut r.text); }
    }

    /// Steps are things done (tools, fixes, waits for you), never drafts or notes; the turn's record wins once it's in.
    pub fn steps(&self) -> usize {
        if !self.trace.is_empty() { self.trace.len() } else { self.rows.iter().filter(|r| matches!(r.kind, RowKind::Step | RowKind::Fix | RowKind::Wait)).count() }
    }

    /// The answer to show under the panel, once there is one.
    pub fn answer(&self) -> Option<&str> {
        if let Some(f) = &self.final_text { return if f.trim().is_empty() { None } else { Some(f) }; }
        if self.done && !self.all.trim().is_empty() { Some(self.all.trim()) } else { None }
    }

    /// The panel's head: while working, a work line (or the wait for you); when done, "Worked for 2m 10s · 7 steps".
    pub fn head(&self, now: Instant, plain: bool) -> String {
        if !self.done {
            if self.needs > 0 { return "Waiting for your approval".into(); }
            let ms = self.started.map(|t| now.saturating_duration_since(t).as_millis()).unwrap_or(0);
            let line = if self.thinking() { "Thinking" } else if plain { WORK_LINES[0] } else { WORK_LINES[(ms / WORK_LINE_MS) as usize % WORK_LINES.len()] };
            return match self.started { Some(t) => format!("{} · {}", line, took_text(now.saturating_duration_since(t))), None => line.into() };
        }
        let n = self.steps();
        let many = format!("{} step{}", n, if n == 1 { "" } else { "s" });
        let head = match (self.took.filter(|d| !d.is_zero()), n) {
            (Some(d), 0) => format!("Reasoned for {}", took_text(d)),
            (Some(d), _) => format!("Worked for {} · {}", took_text(d), many),
            (None, 0) => "Reasoning".into(),
            (None, _) => format!("Worked through {}", many),
        };
        if self.needed { format!("{} · waited for you", head) } else { head }
    }
}

/// One step of a turn's record, as a line: "Read the file · 1.2 s · 830 characters back".
pub fn trace_line(x: &Value) -> String {
    if x.get("correction").and_then(|c| c.as_bool()) == Some(true) {
        return format!("Correction: {}", if s(x, "what").is_empty() { "the app's own check" } else { s(x, "what") });
    }
    let what = if s(x, "what").is_empty() { s(x, "tool") } else { s(x, "what") };
    let secs = x.get("ms").and_then(|m| m.as_f64()).unwrap_or(0.0) / 1000.0;
    let chars = x.get("chars").and_then(|c| c.as_u64()).unwrap_or(0);
    let ok = x.get("ok").and_then(|o| o.as_bool()).unwrap_or(true);
    format!("{}{} · {:.1} s · {} characters back{}", if ok { "" } else { "Failed: " }, clean(what), secs, chars,
            if s(x, "brain").is_empty() { String::new() } else { format!(" · {}", s(x, "brain")) })
}

// ---------- Approval cards ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// A question with set answers (ask_user); the pick goes back as the note. Free text too.
    Ask,
    /// One action (a command, a change, a tool): Allow, Deny, maybe "Allow the rest of this job" and "Allow here today".
    Plain,
    /// File rows to tick (Hands plan): Allow ticked.
    Rows,
    /// Several steps for one job, each ticked (and its file rows, if any).
    Steps,
    /// Steps only you can do, one at a time (walk_me_through).
    Walk,
    /// Cards this page can't show in full (email sorting): answered in Bob's own window for now.
    Elsewhere,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tick { pub id: String, pub on: bool, pub blocked: bool }

/// What a card says when nobody answered it in time.
pub const LEFT: &str = "Not answered, left for later";

/// What a card says once its job ended before anyone answered it.
/// What an offer card asks (Hire it, Set it up, Use it, Switch it on, Add the folder): nothing changes until its
/// button is pressed, and the card stays after its turn ends, so it can still be answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub lead: &'static str,
    pub text: String,
    pub lines: Vec<String>,
    /// What to know before pressing.
    pub warn: Vec<String>,
    /// Why it can't be pressed now ("" when it can).
    pub blocked: String,
    pub yes: String,
}

/// The offer a card shows, for the two events that make one (offer-rent, offer-setup).
pub fn offer_of(ev: &Value) -> Option<Offer> {
    let add = |v: &mut Vec<String>, t: String| if !t.trim().is_empty() { v.push(clean(&t)) };
    let mut o = Offer::default();
    match s(ev, "type") {
        "offer-rent" => {
            let r = &ev["rental"];
            let service = s(r, "service");
            o.lead = "Rented GPU";
            o.yes = "Hire it".into();
            o.text = format!("Run this on {} through {}? It costs money: {}.", s(r, "name"), service, s(ev, "est"));
            add(&mut o.lines, if s(ev, "why").is_empty() { String::new() } else { format!("Why: {}", s(ev, "why")) });
            let price = s(ev, "price");
            add(&mut o.lines, if price.is_empty() { String::new() } else { format!("Price: {}{}", price, if s(r, "cardsText").is_empty() { String::new() } else { format!(" ({})", s(r, "cardsText")) }) });
            if let Some(m) = ev["startMinutes"].as_u64().filter(|m| *m > 0) { o.lines.push(format!("It takes about {m} minutes to start, billed from the start.")); }
            o.lines.push(format!("The chat and any files you attached go to {service}. Tools still run on this computer."));
            if r["plain"] == json!(true) { o.warn.push("The chat travels to this machine over an unencrypted connection.".into()); }
            if r["noTimer"] == json!(true) { o.warn.push("Lambda bills until the machine is removed, and only this app removes it. Keep the app open until the job is done.".into()); }
            o.blocked = clean(s(ev, "blocked"));
        }
        "offer-setup" => {
            let carry = |t: &str| if ev["carryOn"] == json!(true) { format!("{t} Your request then carries on by itself.") } else { t.to_string() };
            match s(ev, "kind") {
                "folder" => {
                    o.lead = "Folder access";
                    o.yes = "Add the folder".into();
                    o.text = format!("Add {} to the folders the model may use?", s(ev, "folder"));
                    o.lines.push(carry(&format!("You can take it off again in {}.", s(ev, "where"))));
                }
                "switch" => {
                    o.lead = "Feature is off";
                    o.yes = "Switch it on".into();
                    o.text = format!("Switch on \"{}\"?", s(ev, "name"));
                    add(&mut o.lines, if s(ev, "what").is_empty() { String::new() } else { format!("The model can then {}.", s(ev, "what")) });
                    add(&mut o.lines, s(ev, "privacy").to_string());
                    if ev["folders"] == json!(true) { o.lines.push("Then choose the folders it may use in Settings, Hands.".into()); }
                    if ev["free"] == json!(true) { o.warn.push("Approvals are set to be skipped, so it acts without asking.".into()); }
                    o.lines.push(carry(&format!("You can switch it off again in {}.", s(ev, "where"))));
                }
                "equip" => {
                    o.lead = "Setup needed";
                    o.yes = "Use it".into();
                    o.text = format!("Use {} to {}?", ev.pointer("/model/name").and_then(|n| n.as_str()).unwrap_or("this model"), s(ev, "say"));
                    o.lines.push(carry("It is already on this computer."));
                    add(&mut o.lines, s(ev, "note").to_string());
                }
                _ => {
                    o.lead = "Setup needed";
                    o.yes = "Set it up".into();
                    let names: Vec<&str> = ev["items"].as_array().into_iter().flatten().map(|i| s(i, "name")).filter(|n| !n.is_empty()).collect();
                    o.text = format!("Download {} (about {}) to {}?", if names.is_empty() { s(ev, "what").to_string() } else { names.join(" and ") }, s(ev, "size"), s(ev, "say"));
                    o.lines.push(carry("Progress shows in Downloads."));
                    add(&mut o.lines, s(ev, "note").to_string());
                    if let Some(gb) = ev["short"].as_f64().filter(|n| *n > 0.0) { o.blocked = format!("Not enough disk space: free about {gb} GB first."); }
                }
            }
        }
        _ => return None,
    }
    o.text = clean(&o.text);
    Some(o)
}

/// Where an offer card's answer goes.
pub fn offer_route(ev: &Value) -> &'static str { if s(ev, "type") == "offer-rent" { "/api/rent/answer" } else { "/api/setup/answer" } }

/// What the chat says after an offer card was answered: Err when the brain couldn't take it.
pub fn offer_done(ev: &Value, r: &Value) -> Result<String, String> {
    if r["ok"] != json!(true) {
        let why = s(r, "why");
        return Err(clean(if why.is_empty() { "That card is too old now. Ask again." } else { why }).replace("Ask me again", "Ask again"));
    }
    let on = r["carryOn"] == json!(true) || ev["carryOn"] == json!(true);
    let then = |t: String| if on { format!("{t} Carrying on with your request.") } else { t };
    Ok(clean(&match s(r, "done") {
        "hired" if r["carryOn"] == json!(true) => format!("Hired {}. Your request runs there now; tools still run on this computer.", s(r, "name")),
        "hired" => format!("Hired {} for your next messages.", s(r, "name")),
        "none" if r["carryOn"] == json!(true) => "Not hired. Your request runs on this computer instead.".into(),
        "none" => "Not now".into(),
        "folder" => then(format!("Added {}.", s(r, "folder"))),
        "equip" => then("Done.".into()),
        "switch" => then(format!("Switched on \"{}\".", s(ev, "name"))),
        "download" => {
            let names: Vec<&str> = r["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str()).collect();
            format!("Downloading {}{}. Progress is in Downloads.{}", names.join(" and "), if s(r, "size").is_empty() { String::new() } else { format!(" (about {})", s(r, "size")) }, if on { " Your request waits in Tasks and carries on when it is in." } else { "" })
        }
        _ => "Done.".into(),
    }))
}

/// One line for what a rented model or machine is doing and what it has cost (rental_run.rs events); None for the
/// ones that show nothing.
pub fn rent_line(ev: &Value) -> Option<String> {
    let (name, service) = (s(ev, "rental"), s(ev, "service"));
    let t = match s(ev, "action") {
        "thinking" => format!("{name}{} answers this. Tools still run on this computer.", if service.is_empty() { String::new() } else { format!(", on {service},") }),
        "back" => format!("{name} couldn't take this ({}), so it runs on this computer.", s(ev, "why").trim_end_matches('.')),
        "start" => format!("Started a rented machine on {service} for {name}. It stops when the job is done, or after {} minutes at the latest.", ev["minutes"]),
        "used" => format!("{name}: about {} so far for this job, about {} this month (an estimate; the service's bill is the record).", s(ev, "usd"), s(ev, "monthUsd")),
        "stop" if ev["stopped"] == json!(true) => format!("Stopped the rented machine on {service} after {} minutes, about {}: {}.", ev["minutes"], s(ev, "usd"), s(ev, "why")),
        "stop" => format!("The rented machine on {service} ({}) couldn't be stopped. Stop it on their website, or in Settings, Rented GPUs, so it doesn't keep billing.", s(ev, "machine")),
        "warn" => s(ev, "text").to_string(),
        "leftover" => {
            let l = ev["machines"].as_array().cloned().unwrap_or_default();
            if l.is_empty() { return None; }
            let each: Vec<String> = l.iter().map(|m| format!("{} {}{}", s(m, "service"), s(m, "id"), m["perHour"].as_f64().filter(|p| *p > 0.0).map(|p| format!(" (about ${p:.2} an hour)")).unwrap_or_default())).collect();
            format!("{} still running from before: {}. Stop {} in Settings, Rented GPUs.", if l.len() == 1 { "A rented machine is".to_string() } else { format!("{} rented machines are", l.len()) }, each.join(", "), if l.len() == 1 { "it" } else { "them" })
        }
        _ => return None,
    };
    Some(clean(&t))
}

pub const CLOSED: &str = "Closed: the job ended";

#[derive(Clone, Debug)]
pub struct CardState {
    pub ev: Value,
    pub kind: CardKind,
    /// Rows: the file rows. Steps: one entry per step (id = its number) with that step's rows under it.
    pub ticks: Vec<Tick>,
    pub step_rows: Vec<Vec<Tick>>,
    /// The typed answer (Ask, "Something else") or the reason given on Deny.
    pub text: String,
    /// What was answered, once it was: "Allowed", "Denied: not now", "Red".
    pub answer: Option<String>,
    /// When it came, to keep cards in order after a reload.
    pub at: Instant,
    pub walk: Walk,
}

/// Where you are on a walk-through card. A key you paste stays in `text` only until it is saved.
#[derive(Clone, Debug, Default)]
pub struct Walk {
    /// The step shown, from 0.
    pub at: usize,
    /// "Done" was pressed once on a step that can't be undone: the next press counts.
    pub sure: bool,
    /// What you typed on each step that asks for a value (never a key).
    pub values: BTreeMap<u64, String>,
    /// The keys saved from this card, by name.
    pub saved: HashSet<String>,
    /// What each step's command did, once run from the card.
    pub ran: HashMap<u64, String>,
    /// A key is being saved, or a command is running.
    pub waiting: bool,
    /// The line above the buttons.
    pub msg: String,
}

/// What pressing Done on a walk-through step needs next.
#[derive(Clone, Debug, PartialEq)]
pub enum WalkNext {
    /// The card moved on, or said what is missing.
    Stay,
    /// Every step is done: send the answer.
    Finish,
    /// POST /api/walk-key with this body first (see `CardState::walk_saved`).
    SaveKey(Value),
}

fn ticks_of(rows: Option<&Value>) -> Vec<Tick> {
    rows.and_then(|r| r.as_array()).into_iter().flatten().map(|r| {
        let blocked = !s(r, "blocked").is_empty();
        let id = match r.get("id") { Some(Value::String(x)) => x.clone(), Some(v) => v.to_string(), None => String::new() };
        Tick { id, on: !blocked, blocked }
    }).collect()
}

impl CardState {
    pub fn new(ev: &Value) -> Self {
        let kind = if ev.pointer("/walk/steps").and_then(|x| x.as_array()).is_some_and(|x| !x.is_empty()) { CardKind::Walk }
            else if ev.pointer("/ask/choices").map(|c| c.is_array()).unwrap_or(false) { CardKind::Ask }
            else if ev.get("sort").is_some() || ev.get("items").is_some() && ev.get("together").is_none() { CardKind::Elsewhere }
            else if ev.get("together").map(|t| t.is_array()).unwrap_or(false) { CardKind::Steps }
            else if ev.get("plan").map(|p| p.is_array()).unwrap_or(false) { CardKind::Rows }
            else { CardKind::Plain };
        let ticks = match kind {
            CardKind::Rows => ticks_of(ev.get("plan")),
            CardKind::Steps => ev["together"].as_array().into_iter().flatten().map(|it| Tick { id: it.get("n").map(|n| n.to_string()).unwrap_or_default(), on: true, blocked: false }).collect(),
            _ => vec![],
        };
        let step_rows = if kind == CardKind::Steps { ev["together"].as_array().into_iter().flatten().map(|it| ticks_of(it.get("plan"))).collect() } else { vec![] };
        CardState { ev: ev.clone(), kind, ticks, step_rows, text: String::new(), answer: None, at: Instant::now(), walk: Walk::default() }
    }

    pub fn id(&self) -> &str { s(&self.ev, "id") }

    /// A card that stays after its turn: a how-to to save, or an offer still to answer.
    pub fn stays(&self) -> bool { self.ev.get("howto").and_then(|x| x.as_bool()) == Some(true) || (self.is_offer() && self.answer.is_none()) }
    pub fn is_offer(&self) -> bool { s(&self.ev, "type").starts_with("offer-") }

    /// The walk-through step shown now.
    pub fn walk_step(&self) -> &Value { &self.ev["walk"]["steps"][self.walk.at] }
    pub fn walk_len(&self) -> usize { self.ev.pointer("/walk/steps").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0) }
    fn walk_n(&self) -> u64 { self.walk_step()["n"].as_u64().unwrap_or(self.walk.at as u64 + 1) }

    /// Shows step `at`, with what was typed there before.
    fn walk_to(&mut self, at: usize) {
        self.walk.at = at;
        self.walk.sure = false;
        self.walk.msg.clear();
        self.text = self.walk.values.get(&self.walk_n()).cloned().unwrap_or_default();
    }

    pub fn walk_back(&mut self) { if self.walk.at > 0 && !self.walk.waiting { self.walk_to(self.walk.at - 1); } }

    fn walk_next(&mut self) -> WalkNext {
        if self.walk.at + 1 >= self.walk_len() { return WalkNext::Finish; }
        self.walk_to(self.walk.at + 1);
        WalkNext::Stay
    }

    /// Done on the step shown: a step that can't be undone needs a second press, and a key is saved before the card
    /// moves on.
    pub fn walk_done(&mut self) -> WalkNext {
        if self.walk.waiting { return WalkNext::Stay; }
        let step = self.walk_step().clone();
        if step["final"] == true && !self.walk.sure {
            self.walk.sure = true;
            self.walk.msg = "This can't be undone. Press Done again to confirm.".into();
            return WalkNext::Stay;
        }
        let (typed, secret) = (self.text.trim().to_string(), s(&step, "secret").to_string());
        if !secret.is_empty() {
            if typed.is_empty() && !self.walk.saved.contains(&secret) {
                self.walk.msg = format!("Paste {secret} first, or press Stop.");
                return WalkNext::Stay;
            }
            if !typed.is_empty() {
                self.walk.waiting = true;
                self.walk.msg = format!("Saving {secret}.");
                return WalkNext::SaveKey(json!({ "id": self.id(), "step": self.walk_n(), "value": typed }));
            }
        } else if !s(&step, "ask").is_empty() { self.walk.values.insert(self.walk_n(), typed); }
        self.walk_next()
    }

    /// The answer of /api/walk-key: the key is dropped from the page and the card moves on, or it says what went wrong.
    pub fn walk_saved(&mut self, r: &Result<Value, String>) -> WalkNext {
        self.walk.waiting = false;
        let secret = s(self.walk_step(), "secret").to_string();
        match r {
            Ok(v) if v["ok"] == true => { self.text.clear(); self.walk.saved.insert(secret); self.walk_next() }
            other => {
                let why = match other { Ok(v) => s(v, "why").to_string(), Err(e) => e.clone() };
                self.walk.msg = format!("Couldn't save {secret}{}. Try again.", if why.is_empty() { String::new() } else { format!(": {}", why.trim_end_matches('.')) });
                WalkNext::Stay
            }
        }
    }

    /// The body of POST /api/walk-run for the step shown (its Run was pressed).
    pub fn walk_run(&mut self) -> Option<(u64, Value)> {
        if self.walk.waiting || s(self.walk_step(), "run").is_empty() { return None; }
        self.walk.waiting = true;
        let n = self.walk_n();
        self.walk.ran.insert(n, "Running.".into());
        Some((n, json!({ "id": self.id(), "step": n })))
    }

    pub fn walk_ran(&mut self, n: u64, r: &Result<Value, String>) {
        self.walk.waiting = false;
        let line = match r {
            Ok(v) if v["ok"] == true => format!("Ran: {}", clean(s(v, "result"))),
            Ok(v) => format!("Didn't run: {}", clean(s(v, "why"))),
            Err(e) => format!("Didn't run: {e}"),
        };
        self.walk.ran.insert(n, line);
    }

    /// The ticked rows (Rows), or the ticked steps with their ticked rows (Steps). A step whose rows are all unticked
    /// counts as unticked.
    pub fn picked_rows(&self) -> Vec<String> { self.ticks.iter().filter(|t| t.on && !t.blocked).map(|t| t.id.clone()).collect() }

    pub fn picked_steps(&self) -> Vec<Value> {
        self.ticks.iter().enumerate().filter(|(_, t)| t.on).filter_map(|(i, t)| {
            let n: Value = serde_json::from_str(&t.id).unwrap_or(Value::Null);
            let rows = self.step_rows.get(i).cloned().unwrap_or_default();
            if rows.is_empty() { return Some(json!({ "n": n })); }
            let on: Vec<String> = rows.iter().filter(|r| r.on && !r.blocked).map(|r| r.id.clone()).collect();
            if on.is_empty() { None } else { Some(json!({ "n": n, "rows": on })) }
        }).collect()
    }

    /// Everything ticked (so "Allow all" rather than "Allow ticked").
    pub fn all_ticked(&self) -> bool {
        self.ticks.iter().all(|t| t.on || t.blocked) && self.step_rows.iter().flatten().all(|r| r.on || r.blocked)
    }

    /// The body of POST /api/approve for an answer, and the words the card shows afterwards.
    /// `how`: "yes", "no", "all" (the rest of this job), "today" (this command here today), or "pick:<choice>".
    pub fn answer_body(&self, how: &str) -> (Value, String) {
        let id = self.id();
        let reason = self.text.trim();
        if let Some(choice) = how.strip_prefix("pick:") {
            return (json!({ "id": id, "allow": true, "note": choice }), format!("You chose: {}", choice));
        }
        // A walk-through card: how far you got and what you entered. A key is never in it.
        if self.kind == CardKind::Walk {
            let (all, stopped) = (self.walk_len(), how != "yes");
            let done = if stopped { self.walk.at } else { all };
            let note = json!({ "done": done, "stopped": stopped, "why": "", "values": self.walk.values });
            return (json!({ "id": id, "allow": true, "note": note.to_string() }), if stopped { format!("Stopped after {done} of {all} steps") } else { format!("Did all {all} steps") });
        }
        // A how-to card: Save keeps the steps under the name typed (or the one offered); Not now drops them.
        if self.ev.get("howto").and_then(|x| x.as_bool()) == Some(true) {
            return if how == "no" { (json!({ "id": id, "allow": false }), "Not saved".into()) }
                else { (json!({ "id": id, "allow": true, "note": reason }), format!("Saved as a how-to: {}", if reason.is_empty() { s(&self.ev, "name") } else { reason })) };
        }
        match (how, self.kind) {
            ("no", _) => {
                let mut b = json!({ "id": id, "allow": false });
                if !reason.is_empty() && self.kind != CardKind::Ask { b["note"] = json!(reason); }
                (b, if reason.is_empty() || self.kind == CardKind::Ask { "Denied".into() } else { format!("Denied: {}", reason) })
            }
            ("all", _) => (json!({ "id": id, "allow": "all" }), "Allowed for the rest of this job".into()),
            ("today", _) => (json!({ "id": id, "allow": "today" }), "Allowed here for today".into()),
            (_, CardKind::Rows) => {
                let rows = self.picked_rows();
                let n = self.ticks.len();
                (json!({ "id": id, "allow": true, "rows": rows }), format!("Allowed {} of {}", rows.len(), n))
            }
            (_, CardKind::Steps) => {
                let n = self.ticks.len();
                if self.all_ticked() { return (json!({ "id": id, "allow": true }), format!("Allowed all {}", n)); }
                let items = self.picked_steps();
                let k = items.len();
                (json!({ "id": id, "allow": true, "items": items }), format!("Allowed {} of {}", k, n))
            }
            _ => (json!({ "id": id, "allow": true }), "Allowed".into()),
        }
    }
}

// ---------- One conversation ----------

/// What the page draws, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A message from the chat model (yours, a card, a problem; and with the panel off, everything).
    Msg(usize),
    /// The reasoning panel of a turn.
    Think(String),
    /// A turn's answer, under its panel.
    Answer(String),
}

pub struct Conversation {
    pub chat: Chat,
    pub thinks: HashMap<String, Think>,
    pub cards: HashMap<String, CardState>,
    /// "Show reasoning" (thinkBubble): steps and drafts go in the panel; off, they're in the chat as lines.
    pub think_on: bool,
    /// Cards from jobs in other chats: (chat, card id, text).
    pub elsewhere: Vec<(String, String, String)>,
    /// Images attached to your messages in saved chats: message index to count.
    pub pics: HashMap<usize, usize>,
    /// Another window took back or changed a message here (Try again, Edit): load the history again.
    pub reload: bool,
    /// Gaming mode keeps Effort on Low.
    pub gaming: Option<bool>,
    /// Saved messages' ids, edits and earlier versions (from the history), by message index.
    pub meta: HashMap<usize, MsgMeta>,
    /// "Try again, Edit and Delete" (chatRedo, on unless turned off).
    pub redo_on: bool,
    /// The last turn gave up (the same call three times): offer to try again on High.
    pub stuck: bool,
    /// Your messages whose turn changed files, notes or memory (Undo changes), by message id.
    pub undo_asks: HashSet<String>,
    /// How full the chat memory was on the last reply in this chat.
    pub fill: Option<Fill>,
    /// The rental in the slot (Settings, Rented GPUs), "" when there is none, and whether your messages run on it
    /// (off when the app starts).
    pub rented: String,
    pub rent_on: bool,
    /// The last reply's speed in this chat.
    pub speed: Option<Speed>,
    /// What the assistant decided on its own on the way to an answer (by message index).
    pub decisions: HashMap<usize, Vec<Decision>>,
    /// Jobs, the job receipt: what a job changed, ran and read, under its answer (by message index).
    pub receipts: HashMap<usize, Vec<ReceiptItem>>,
    /// A receipt line's Undo once pressed: its undo id to what the brain said.
    pub undone: HashMap<String, String>,
    /// Passwords made in this chat, shown in their own boxes until they are dismissed. Never saved: they aren't part
    /// of the messages, so loading the history again keeps them and closing the chat forgets them.
    pub secrets: Vec<Secret>,
    /// Jobs, the time limit: the running job's clock (started and ends, ms since 1970).
    pub clock: Option<(u64, u64)>,
    seen_cards: HashSet<String>,
}

/// A password box (the `secret-note` event).
#[derive(Clone, Debug, PartialEq)]
pub struct Secret { pub title: String, pub items: Vec<String>, pub note: String }

/// One line of a job receipt: a file changed (with its Undo id, when it can be put back), a command run or a page read.
#[derive(Clone, Debug, PartialEq)]
pub struct ReceiptItem { pub kind: String, pub what: String, pub text: String, pub undo: String }

/// The receipt a saved answer carries (`receipt: [{ kind, what, path | text | url, undo }]`).
pub fn parse_receipt(v: &Value) -> Vec<ReceiptItem> {
    v.as_array().into_iter().flatten().filter_map(|i| {
        let kind = s(i, "kind");
        let text = match kind { "file" => s(i, "path"), "command" => s(i, "text"), "page" => s(i, "url"), _ => return None };
        Some(ReceiptItem { kind: kind.into(), what: clean(s(i, "what")), text: clean(text), undo: s(i, "undo").into() })
    }).collect()
}

/// The receipt's heading: "2 files changed, 1 command run, 1 page read".
pub fn receipt_summary(items: &[ReceiptItem]) -> String {
    let n = |k: &str| items.iter().filter(|i| i.kind == k).count();
    let part = |c: usize, one: &str, many: &str, done: &str| (c > 0).then(|| format!("{} {} {}", c, if c == 1 { one } else { many }, done));
    [part(n("file"), "file", "files", "changed"), part(n("command"), "command", "commands", "run"), part(n("page"), "page", "pages", "read")]
        .into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// The time bar's words (job-helps.js clockText).
pub fn clock_text(ends: u64, now: u64) -> String {
    let left = ends.saturating_sub(now);
    let m = left.div_ceil(60_000);
    if left == 0 { "Time is up for this job".into() } else if m <= 1 { "Under a minute left for this job".into() } else { format!("{} minutes left for this job", m) }
}

/// file:line in a reply (job-helps.js FILE_LINE): a full Windows or Unix path to a file with an extension, then a
/// line number. Returns (start byte, end byte, file, line).
pub fn file_lines(text: &str) -> Vec<(usize, usize, String, u64)> {
    let mut out = vec![];
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let win = i + 2 < b.len() && b[i].is_ascii_alphabetic() && b[i + 1] == b':' && b[i + 2] == b'\\';
        let unix = b[i] == b'/';
        let prev_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b"_/.:\\-".contains(&b[i - 1]));
        if !(win || unix) || !prev_ok { i += 1; continue; }
        // The path runs to the first character a path here can't hold.
        let mut j = i;
        while j < b.len() && !(b[j].is_ascii_whitespace() || b"*?\"<>|`()[]".contains(&b[j])) { j += 1; }
        let span = &text[i..j];
        // The last ":<digits>" that follows a name with an extension.
        let mut found = None;
        for (k, _) in span.match_indices(':').filter(|(k, _)| !(win && *k == 1)) {
            let digits: String = span[k + 1..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() || digits.len() > 7 { continue; }
            let file = &span[..k];
            let name = file.rsplit(['/', '\\']).next().unwrap_or("");
            let ext_ok = name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && (1..=8).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()));
            let dirs_ok = if win { file.matches('\\').count() >= 1 } else { file.matches('/').count() >= 2 && !file.contains("//") };
            if ext_ok && dirs_ok { found = Some((k, digits)); break; }
        }
        match found {
            Some((k, digits)) => {
                let mut end = i + k + 1 + digits.len();
                // A ":column" after the line is part of the link.
                if text[end..].starts_with(':') { let col = text[end + 1..].chars().take_while(|c| c.is_ascii_digit()).count(); if (1..=5).contains(&col) { end += 1 + col; } }
                out.push((i, end, span[..k].to_string(), digits.parse().unwrap_or(0)));
                i = end;
            }
            None => i = j.max(i + 1),
        }
    }
    out
}

/// A reply with each file:line outside code made a markdown link to `editor_url` (Jobs, Clickable file:line links).
pub fn link_file_lines(text: &str, editor: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for (n, l) in text.split('\n').enumerate() {
        if n > 0 { out.push('\n'); }
        if l.trim_start().starts_with("```") { fenced = !fenced; out.push_str(l); continue; }
        if fenced || l.contains('`') || l.contains("](") { out.push_str(l); continue; }
        let mut at = 0;
        for (a, b, file, line) in file_lines(l) {
            out.push_str(&l[at..a]);
            let url = editor_url(editor, &file, line);
            let url = if url == file { format!("file:///{}", file.replace('\\', "/").trim_start_matches('/')) } else { url };
            out.push_str(&format!("[{}](<{}>)", &l[a..b], url));
            at = b;
        }
        out.push_str(&l[at..]);
    }
    out
}

/// The address a file:line link opens: the editor's own (vscode://file/...:42), or the file itself for "system".
pub fn editor_url(editor: &str, file: &str, line: u64) -> String {
    if !["vscode", "cursor", "vscodium"].contains(&editor) { return file.to_string(); }
    let f = file.replace('\\', "/");
    let f = f.trim_start_matches('/');
    let esc: String = f.chars().map(|c| match c { ' ' => "%20".into(), '#' => "%23".into(), '?' => "%3F".into(), '%' => "%25".into(), c => c.to_string() }).collect();
    format!("{}://file/{}{}", editor, if file.starts_with('/') { format!("/{}", esc) } else { esc }, if line > 0 { format!(":{}", line) } else { String::new() })
}

/// A saved message's id, whether it was edited, and its earlier versions (oldest first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MsgMeta { pub id: String, pub edited: bool, pub versions: Vec<String> }

/// Something the assistant decided by itself, for you to check: the pick, the other choices, why, and how hard it is to
/// change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decision { pub pick: String, pub others: String, pub why: String, pub change: String }

pub fn parse_decisions(v: &Value) -> Vec<Decision> {
    let one = |d: &Value, k: &str| clean(s(d, k)).trim().to_string();
    v.as_array().into_iter().flatten().map(|d| Decision { pick: one(d, "pick"), others: one(d, "others"), why: one(d, "why"), change: one(d, "change") }).filter(|d| !d.pick.is_empty()).collect()
}

/// Who answers in a chat (GET /api/chat-hat): the pick ("" is Automatic) and the choices as (id, name). No choices: this
/// chat can't have one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answers { pub hat: String, pub choices: Vec<(String, String)> }

impl Answers {
    pub fn from(v: &Value) -> Self {
        if v["canWear"] != true { return Answers::default(); }
        Answers { hat: s(v, "hat").into(), choices: v["choices"].as_array().into_iter().flatten().map(|c| (s(c, "id").to_string(), s(c, "label").to_string())).collect() }
    }
    pub fn label(&self) -> &str { self.choices.iter().find(|c| c.0 == self.hat).map(|c| c.1.as_str()).unwrap_or("Automatic") }
}

/// What the menu under a message offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAct { Copy, ReadAloud, TryAgain, TryHarder, Edit, Delete, SaveTest, SaveLesson, UndoChanges }

impl MenuAct {
    pub fn label(self) -> &'static str {
        match self {
            MenuAct::Copy => "Copy", MenuAct::ReadAloud => "Read aloud", MenuAct::TryAgain => "Try again",
            MenuAct::TryHarder => "Try again on High", MenuAct::Edit => "Edit", MenuAct::Delete => "Delete",
            MenuAct::SaveTest => "Save as a test", MenuAct::SaveLesson => "Save as a lesson", MenuAct::UndoChanges => "Undo changes",
        }
    }
}

/// POST /api/chat/redo: Try again (no id, no text: your latest message is answered afresh) or Edit (your message
/// `id` gets `text` and is sent again). What came after it is kept with it as an earlier version.
pub fn redo_body(session: &str, id: Option<&str>, text: Option<&str>) -> Value {
    let mut b = json!({ "sessionId": session });
    if let Some(i) = id { b["id"] = json!(i); }
    if let Some(t) = text { b["text"] = json!(t); }
    b
}

/// POST /api/chat after a redo: the message is already in the chat, so it isn't added twice.
pub fn resend_body(session: &str, redo: &Value, effort: Effort) -> Value {
    let edited = redo.get("edited").and_then(|e| e.as_bool()) == Some(true);
    json!({ "sessionId": session, "text": s(redo, "text"), "redo": if edited { "edit" } else { "again" }, "effort": effort.key() })
}

impl Conversation {
    pub fn new(session: &str, think_on: bool) -> Self {
        Conversation { chat: Chat::new(session), thinks: HashMap::new(), cards: HashMap::new(), think_on, elsewhere: vec![], pics: HashMap::new(), reload: false, gaming: None,
                       meta: HashMap::new(), redo_on: true, stuck: false, undo_asks: HashSet::new(), fill: None, rented: String::new(), rent_on: false, speed: None, receipts: HashMap::new(), undone: HashMap::new(), secrets: vec![], decisions: HashMap::new(), clock: None, seen_cards: HashSet::new() }
    }

    fn keep_meta(&mut self, m: &Value) {
        let id = s(m, "id");
        if id.is_empty() { return; }
        let versions = m.get("versions").and_then(|v| v.as_array()).map(|a| a.iter().map(|x| clean(s(x, "text"))).collect()).unwrap_or_default();
        let edited = m.get("edited").map(|e| !e.is_null() && e != &json!(false)).unwrap_or(false);
        self.meta.insert(self.chat.msgs.len() - 1, MsgMeta { id: id.into(), edited, versions });
    }

    /// The message index of the answer Try again would replace: the last reply after your last message.
    pub fn latest_answer(&self) -> Option<usize> {
        let msgs = &self.chat.msgs;
        let you = msgs.iter().rposition(|m| m.kind == Kind::You)?;
        msgs.iter().enumerate().skip(you + 1).filter(|(_, m)| m.kind == Kind::Bob).map(|(i, _)| i).last()
    }

    /// What the menu under message `i` offers now. Copy always; Read aloud on replies when voice can speak; the
    /// changes only on saved messages, with "Try again, Edit and Delete" on and no reply being written.
    pub fn menu(&self, i: usize, can_speak: bool) -> Vec<MenuAct> {
        let Some(m) = self.chat.msgs.get(i) else { return vec![] };
        let mut out = vec![];
        if !matches!(m.kind, Kind::You | Kind::Bob) { return out; }
        out.push(MenuAct::Copy);
        if m.kind == Kind::Bob && can_speak { out.push(MenuAct::ReadAloud); }
        let saved = self.meta.get(&i).map(|x| !x.id.is_empty()).unwrap_or(false);
        if !saved || self.busy() { return out; }
        let id = &self.meta[&i].id;
        match m.kind {
            Kind::You => {
                if self.redo_on { out.extend([MenuAct::Edit, MenuAct::Delete]); }
                if self.undo_asks.contains(id) { out.push(MenuAct::UndoChanges); }
            }
            _ => {
                if self.redo_on && self.latest_answer() == Some(i) {
                    out.push(MenuAct::TryAgain);
                    if self.stuck { out.push(MenuAct::TryHarder); }
                }
                if self.redo_on { out.extend([MenuAct::Edit, MenuAct::Delete]); }
                out.extend([MenuAct::SaveTest, MenuAct::SaveLesson]);
            }
        }
        out
    }

    pub fn session(&self) -> &str { &self.chat.session }
    pub fn busy(&self) -> bool { self.chat.busy }

    fn push(&mut self, kind: Kind, text: &str, turn: &str) { self.chat.msgs.push(Msg { kind, text: clean(text), turn: turn.into(), card: None }); }

    /// /api/history: [{ role, content, step?, steps?, at?, pics?, correction?, forgotten? }]. Each of your messages
    /// starts a turn; what was written on the way to an answer goes in that turn's panel.
    pub fn load_history(&mut self, list: &Value) {
        self.chat.msgs.clear();
        self.thinks.clear();
        self.pics.clear();
        self.meta.clear();
        self.receipts.clear();
        self.decisions.clear();
        self.fill = None;
        self.speed = None;
        self.reload = false;
        let mut turn = String::from("h0");
        let (mut asked, mut end) = (0u64, 0u64);
        let close = |thinks: &mut HashMap<String, Think>, turn: &str, asked: u64, end: u64| {
            if let Some(t) = thinks.get_mut(turn) { if asked > 0 && end > asked { t.took = Some(Duration::from_millis(end - asked)); } }
        };
        for (k, m) in list.as_array().into_iter().flatten().enumerate() {
            if m.get("forgotten").and_then(|x| x.as_bool()) == Some(true) { continue; }
            let text = s(m, "content");
            let at = m.get("at").and_then(|x| x.as_u64()).unwrap_or(0);
            if s(m, "role") == "user" {
                close(&mut self.thinks, &turn, asked, end);
                turn = format!("h{}", k + 1);
                asked = at; end = 0;
                self.push(Kind::You, text, &turn);
                self.keep_meta(m);
                let n = m.get("pics").and_then(|p| p.as_array()).map(|a| a.len()).unwrap_or(0);
                if n > 0 { self.pics.insert(self.chat.msgs.len() - 1, n); }
                continue;
            }
            if s(m, "role") != "assistant" { continue; }
            end = end.max(at);
            if let Some(f) = m.get("fill").and_then(Fill::from) { self.fill = Some(f); }
            if let Some(sp) = m.get("speed").and_then(Speed::from) { self.speed = Some(sp); }
            let correction = s(m, "correction");
            if m.get("step").and_then(|x| x.as_bool()) == Some(true) {
                if self.think_on {
                    let t = self.thinks.entry(turn.clone()).or_insert_with(|| Think { done: true, ..Default::default() });
                    if !text.trim().is_empty() { t.row(RowKind::Draft, text.trim()); }
                    if !correction.is_empty() { t.row(RowKind::Fix, correction); }
                } else if !text.trim().is_empty() { self.push(Kind::Step, text, &turn); }
                continue;
            }
            let media = m.get("media").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
            if text.trim().is_empty() && media == 0 {
                if !correction.is_empty() { self.push(Kind::Problem, correction, &turn); }
                continue;
            }
            if let Some(steps) = m.get("steps").and_then(|x| x.as_array()).filter(|a| !a.is_empty()) {
                let t = self.thinks.entry(turn.clone()).or_insert_with(|| Think { done: true, ..Default::default() });
                t.trace = steps.clone();
            }
            self.push(Kind::Bob, if text.trim().is_empty() { "(Created a file.)" } else { text }, &turn);
            self.keep_meta(m);
            let decided = parse_decisions(&m["decisions"]);
            if !decided.is_empty() { self.decisions.insert(self.chat.msgs.len() - 1, decided); }
            if let Some(r) = m.get("receipt").map(parse_receipt).filter(|r| !r.is_empty()) { self.receipts.insert(self.chat.msgs.len() - 1, r); }
            if !correction.is_empty() { self.push(Kind::Problem, correction, &turn); }
        }
        close(&mut self.thinks, &turn, asked, end);
        // A how-to card (save these steps?) isn't in the chat's history: it stays at the end after a reload, so the
        // card that came as the job ended can still be answered.
        let mut keep: Vec<&CardState> = self.cards.values().filter(|c| c.stays() && (s(&c.ev, "sessionId").is_empty() || s(&c.ev, "sessionId") == self.chat.session)).collect();
        keep.sort_by_key(|c| c.at);
        for c in keep {
            self.chat.msgs.push(Msg { kind: Kind::Card, text: s(&c.ev, "text").into(), turn: turn.clone(), card: Some(bob_talk::chat::Card { id: c.id().into(), choices: vec![], simple: true, answer: c.answer.clone() }) });
        }
        // Later events carry new turn ids: none of these old ones are current.
        self.chat.turn.clear();
        self.chat.busy = false;
    }

    /// What you typed: in the chat at once; the reply follows on the stream.
    pub fn said(&mut self, text: &str, pics: usize) {
        self.chat.said(text);
        if pics > 0 { self.pics.insert(self.chat.msgs.len() - 1, pics); }
    }

    fn mine(&self, ev: &Value) -> bool { ev.get("sessionId").and_then(|x| x.as_str()) == Some(self.chat.session.as_str()) }

    fn live_think(&mut self, ev: &Value) -> Option<&mut Think> {
        if !self.think_on || !self.mine(ev) { return None; }
        let turn = ev.get("turnId").and_then(|x| x.as_str()).unwrap_or(self.chat.turn.as_str()).to_string();
        let turn = if turn.is_empty() { self.chat.turn.clone() } else { turn };
        self.thinks.get_mut(&turn).filter(|t| t.live)
    }

    /// One event from /api/events. Returns true when anything on the page changed.
    pub fn on_event(&mut self, ev: &Value) -> bool {
        let t = s(ev, "type");
        match t {
            "gaming-lock" => { self.gaming = ev.get("on").and_then(|x| x.as_bool()); return true; }
            // The session changed by itself (a game started or closed, or the card went quiet): one line says so.
            "session" if !s(ev, "line").is_empty() => {
                let line = s(ev, "line").to_string();
                self.push(Kind::Note, &line, "");
                return true;
            }
            // A reminder that came due (or a routine's tap on the shoulder): a line in the open chat, as Bob adds it.
            // The window also brings it to the front (crates/app/src/main.rs).
            "reminder" => {
                let (title, under) = lightsmith_shell::reminder_words(ev);
                let line = if under.is_empty() { title } else { format!("{title} ({under})") };
                self.push(Kind::Note, &line, "");
                return true;
            }
            // Self-improvement put a change in use, or took one back: told once, over nothing (improve_history.rs).
            "evolved" => {
                self.push(Kind::Note, s(ev, "text"), "");
                return true;
            }
            // A check-in that found something: what needs you, in the open chat.
            "checkin" => {
                let items: Vec<String> = ev.get("items").and_then(|i| i.as_array()).into_iter().flatten()
                    .map(|i| if s(i, "detail").is_empty() { s(i, "title").to_string() } else { format!("{}: {}", s(i, "title"), s(i, "detail")) }).collect();
                if items.is_empty() { return false; }
                self.push(Kind::Note, &format!("Check-in: {} need{} your attention. {}", if items.len() == 1 { "1 item".into() } else { format!("{} items", items.len()) }, if items.len() == 1 { "s" } else { "" }, items.join(" ")), "");
                return true;
            }
            // Jobs, the time limit: the bar along the bottom while the job runs.
            "job-clock" if self.mine(ev) => {
                let at = |k: &str| ev.get(k).and_then(|x| x.as_u64());
                self.clock = if ev.get("done").and_then(|x| x.as_bool()) == Some(true) { None } else { at("startedAt").zip(at("endsAt")) };
                return true;
            }
            "approval" => {
                let id = s(ev, "id").to_string();
                // A page that connects is handed the cards still waiting; one already shown isn't added twice.
                if !id.is_empty() && !self.seen_cards.insert(id.clone()) { return false; }
                let sid = s(ev, "sessionId");
                if !sid.is_empty() && sid != self.chat.session {
                    let text = if s(ev, "text").is_empty() { ev.pointer("/ask/question").and_then(|q| q.as_str()).unwrap_or("") } else { s(ev, "text") };
                    self.elsewhere.push((sid.to_string(), id, clean(text)));
                    return true;
                }
                if !id.is_empty() { self.cards.insert(id.clone(), CardState::new(ev)); }
                // A how-to card (save these steps?) doesn't hold the job up, so the panel doesn't wait on it.
                let howto = ev.get("howto").and_then(|x| x.as_bool()) == Some(true);
                if let Some(th) = self.live_think(ev).filter(|_| !howto) {
                    th.needs += 1; th.needed = true;
                    let text = if s(ev, "text").is_empty() { ev.pointer("/ask/question").and_then(|q| q.as_str()).unwrap_or("") } else { s(ev, "text") };
                    let lead = if ev.get("walk").is_some() { "Waiting for you to do" } else { "Waiting for your approval" };
                    th.row(RowKind::Wait, &format!("{lead}: {text}"));
                }
                self.chat.on_event(ev);
                return true;
            }
            // Mesh pairing: another computer asks to pair with this one. The answer is given in Settings, where both
            // numbers can be checked side by side.
            "pair-ask" => {
                let name = if s(ev, "name").is_empty() { s(ev, "address") } else { s(ev, "name") };
                self.push(Kind::Note, &format!("{name} wants to pair with this computer (number {}). Answer in Settings, Mesh, Pair a computer.", s(ev, "number")), "");
                return true;
            }
            "pair-done" => {
                let name = if s(ev, "name").is_empty() { s(ev, "address") } else { s(ev, "name") };
                if !name.is_empty() { self.push(Kind::Note, &format!("Paired with {name}."), ""); return true; }
                return false;
            }
            "offer-rent" | "offer-setup" => {
                let id = s(ev, "id").to_string();
                let here = s(ev, "sessionId").is_empty() || self.mine(ev);
                if !here || id.is_empty() || !self.seen_cards.insert(id.clone()) { return false; }
                let text = offer_of(ev).map(|o| o.text).unwrap_or_default();
                self.cards.insert(id.clone(), CardState::new(ev));
                let turn = self.chat.turn.clone();
                self.chat.msgs.push(Msg { kind: Kind::Card, text, turn, card: Some(bob_talk::chat::Card { id, choices: vec![], simple: true, answer: None }) });
                return true;
            }
            "rent" => {
                if s(ev, "action") == "slot" { self.rented = s(ev, "rental").to_string(); if self.rented.is_empty() { self.rent_on = false; } return true; }
                if !s(ev, "sessionId").is_empty() && !self.mine(ev) { return false; }
                let Some(line) = rent_line(ev) else { return false };
                let bad = s(ev, "action") == "leftover" || (s(ev, "action") == "stop" && ev["stopped"] != json!(true));
                if !bad { if let Some(th) = self.live_think(ev) { th.row(RowKind::Note, &line); return true; } }
                self.push(if bad { Kind::Problem } else { Kind::Note }, &line, "");
                return true;
            }
            "approval-result" => {
                let id = s(ev, "id").to_string();
                let allowed = ev.get("allowed").and_then(|x| x.as_bool()).unwrap_or(false);
                self.elsewhere.retain(|e| e.1 != id);
                // Nobody answered in time: not a no. The job goes on, and asks for that step again when you carry on.
                let late = ev["unanswered"] == true;
                if let Some(c) = self.cards.get_mut(&id) {
                    if c.answer.is_none() { c.answer = Some(match (allowed, c.kind) { (true, _) => "Allowed", (false, CardKind::Ask | CardKind::Walk) => "No answer", _ if late => LEFT, _ => "Denied" }.into()); }
                }
                for th in self.thinks.values_mut().filter(|th| th.live && th.needs > 0) {
                    if let Some(r) = th.rows.iter_mut().find(|r| r.kind == RowKind::Wait && r.answered.is_none()) { r.answered = Some(allowed); th.needs -= 1; break; }
                }
                self.chat.on_event(ev);
                return true;
            }
            "rewound" | "msg-edited" | "edited" => { if self.mine(ev) { self.reload = true; return true; } return false; }
            "turn-changed" => { if !s(ev, "askId").is_empty() { self.undo_asks.insert(s(ev, "askId").to_string()); return true; } return false; }
            "secret-note" => {
                let items: Vec<String> = ev.get("items").and_then(|l| l.as_array()).into_iter().flatten().filter_map(|x| x.as_str()).map(str::to_string).collect();
                if !self.mine(ev) || items.is_empty() { return false; }
                self.secrets.push(Secret { title: clean(s(ev, "title")), items, note: clean(s(ev, "note")) });
                return true;
            }
            "stuck" => { if self.mine(ev) { self.stuck = true; return true; } return false; }
            "chat-fill" => {
                if let (true, Some(f)) = (self.mine(ev), Fill::from(ev)) { self.fill = Some(f); return true; }
                return false;
            }
            "reply-speed" => {
                if let (true, Some(sp)) = (self.mine(ev), ev.get("speed").and_then(Speed::from)) { self.speed = Some(sp); return true; }
                return false;
            }
            _ => {}
        }
        if self.mine(ev) {
            match t {
                "start" => {
                    self.stuck = false;
                    let turn = s(ev, "turnId").to_string();
                    let changed = self.chat.on_event(ev);
                    if changed && self.think_on { self.thinks.insert(turn, Think::live()); }
                    return changed;
                }
                "final" => {
                    let text = s(ev, "text").to_string();
                    if let Some(th) = self.live_think(ev) { th.final_text = Some(clean(&text)); return true; }
                    return false;
                }
                "steps" => {
                    let list = ev.get("list").and_then(|l| l.as_array()).cloned().unwrap_or_default();
                    let turn = self.chat.turn.clone();
                    if list.is_empty() { return false; }
                    if let Some(th) = self.thinks.get_mut(&turn) { th.trace = list; return true; }
                    return false;
                }
                "retry-note" => {
                    let text = s(ev, "text").to_string();
                    if let Some(th) = self.live_think(ev) { th.row(RowKind::Note, &text); return true; }
                    let turn = self.chat.turn.clone();
                    if !text.is_empty() { self.push(Kind::Note, &text, &turn); return true; }
                    return false;
                }
                // Borrow a brain (Mesh): another of your devices writes this reply, or hands it back.
                "borrow" => {
                    let name = s(ev, "name").to_string();
                    let line = if s(ev, "action") == "start" {
                        let brain = s(ev, "brain");
                        format!("Borrowed model: {name}{} writes this reply. Tools still run on this computer.", if brain.is_empty() { String::new() } else { format!(" ({brain})") })
                    } else {
                        let what = if s(ev, "why") == "too slow" { "did not answer in time" } else if ev.get("partial").and_then(|p| p.as_bool()) == Some(true) { "stopped mid-reply" } else { "could not take it" };
                        format!("{name} {what}, so this computer writes the reply.")
                    };
                    if let Some(th) = self.live_think(ev) { th.row(RowKind::Note, &line); return true; }
                    let turn = self.chat.turn.clone();
                    self.push(Kind::Note, &line, &turn);
                    return true;
                }
                "hat" => {
                    if s(ev, "hat") == "reviewer" && ev.get("quiet").and_then(|q| q.as_bool()) == Some(true) { return false; }
                    let line = if s(ev, "hat") == "reviewer" { "The review model checks the work".to_string() }
                        else if !s(ev, "label").is_empty() { format!("Switched to the {} model", s(ev, "label")) } else { "Switched model".to_string() };
                    if let Some(th) = self.live_think(ev) { th.row(RowKind::Note, &line); return true; }
                    return false;
                }
                "image" | "audio" | "video" | "diagram" => {
                    let what = match t { "image" => "Image", "audio" => "Audio", "video" => "Video", _ => "Diagram" };
                    let file = if s(ev, "file").is_empty() { s(ev, "url") } else { s(ev, "file") };
                    let turn = self.chat.turn.clone();
                    self.push(Kind::Note, &format!("{} created: {}", what, file), &turn);
                    return true;
                }
                _ => {}
            }
        }
        // A finished turn is saved with its message ids (Edit, Try again, Delete need them): load it again.
        if t == "done" && self.mine(ev) {
            self.clock = None;
            self.reload = true;
            // A card still open when its job ends (Stop, an error, the brain moving on) can't be answered any more:
            // close it so it doesn't stay lit and waiting in the chat.
            let turn = s(ev, "turnId");
            for c in self.cards.values_mut().filter(|c| c.answer.is_none() && !c.stays()) {
                let ct = s(&c.ev, "turnId");
                if turn.is_empty() || ct.is_empty() || ct == turn { c.answer = Some(CLOSED.into()); }
            }
        }
        // The panel takes the steps, drafts and fixes of a turn it holds; the chat model keeps its own record too.
        let (text, chars) = (s(ev, "text").to_string(), ev.get("chars").and_then(|c| c.as_u64()).map(|n| n as usize));
        let summary = if s(ev, "summary").is_empty() { s(ev, "name").to_string() } else { s(ev, "summary").to_string() };
        let hidden_tool = s(ev, "summary").starts_with("hat:") || s(ev, "name") == "edit_my_message";
        let turn_ok = { let tid = s(ev, "turnId"); tid.is_empty() || self.chat.turn.is_empty() || tid == self.chat.turn };
        // Reasoning lives only in the panel; with "Show reasoning" off it is not shown at all.
        if matches!(t, "think" | "think-start") {
            return turn_ok && self.live_think(ev).map(|th| { if t == "think" { th.thought(&text) } else { th.new_thought = true } }).is_some();
        }
        if turn_ok {
            if let Some(th) = self.live_think(ev) {
                match t {
                    "token" if th.final_text.is_none() => { th.all.push_str(&clean(&text)); th.draft(&text); }
                    "token-undo" if th.final_text.is_none() => th.undo(chars),
                    "tool" if !hidden_tool => th.row(RowKind::Step, &summary),
                    "correction" => th.row(RowKind::Fix, &text),
                    "announce" | "busy-note" if !text.is_empty() => th.row(RowKind::Note, &text),
                    "error" => th.row(RowKind::Fix, if text.is_empty() { "Something went wrong." } else { &text }),
                    "done" => { th.done = true; th.needs = 0; th.took = th.started.map(|t| t.elapsed()); }
                    _ => {}
                }
            }
        }
        self.chat.on_event(ev)
    }

    /// The order the page draws things in. With the panel on, a live turn's replies, steps and notes are in its panel,
    /// which sits above its first reply; the answer comes after the turn's last message (cards included).
    pub fn items(&self) -> Vec<Item> {
        let msgs = &self.chat.msgs;
        if !self.think_on && self.thinks.is_empty() { return (0..msgs.len()).map(Item::Msg).collect(); }
        // Each turn's first and last message that isn't yours (your message carries the turn before it).
        let mut first: HashMap<&str, usize> = HashMap::new();
        let mut last: HashMap<&str, usize> = HashMap::new();
        for (i, m) in msgs.iter().enumerate() {
            if m.kind == Kind::You { continue; }
            first.entry(m.turn.as_str()).or_insert(i);
            last.insert(m.turn.as_str(), i);
        }
        let hides = |m: &Msg| self.thinks.get(&m.turn).map(|t| t.live).unwrap_or(false) && matches!(m.kind, Kind::Bob | Kind::Step | Kind::Note);
        let mut out = vec![];
        let mut placed: HashSet<&str> = HashSet::new();
        for (i, m) in msgs.iter().enumerate() {
            let tn = m.turn.as_str();
            if first.get(tn) == Some(&i) && self.thinks.contains_key(tn) { out.push(Item::Think(tn.to_string())); placed.insert(tn); }
            if !hides(m) { out.push(Item::Msg(i)); }
            if last.get(tn) == Some(&i) {
                if let Some(th) = self.thinks.get(tn) { if th.live && th.answer().is_some() { out.push(Item::Answer(tn.to_string())); } }
            }
        }
        // A live turn with nothing left in the chat (all of it went in the panel): at the end.
        let mut rest: Vec<(&String, &Think)> = self.thinks.iter().filter(|(k, t)| t.live && !placed.contains(k.as_str())).collect();
        rest.sort_by_key(|(_, t)| t.started);
        for (k, t) in rest {
            out.push(Item::Think(k.clone()));
            if t.answer().is_some() { out.push(Item::Answer(k.clone())); }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(v: Value) -> Value { v }

    #[test]
    fn the_speed_readout_follows_reply_speed_and_the_saved_chat() {
        let mut c = Conversation::new("main", true);
        assert_eq!(c.speed, None);
        let sp = json!({ "total": { "requests": 2, "reported": 2, "readTokens": 1830, "cachedTokens": 6020, "wroteTokens": 812,
            "readTps": 2140.4, "writeTps": 52.31, "cachePct": 76.7, "drafted": 1000, "accepted": 720, "acceptPct": 72.0,
            "firstTokenMs": 420.0, "wallMs": 12400.0, "overheadMs": 50.0 },
            "requests": [{ "model": "qwen", "readTps": 2000.0, "writeTps": 50.0, "cachePct": 70.0 }, { "model": "qwen", "readTps": null, "writeTps": 55.0, "cachePct": null }] });
        c.load_history(&json!([{ "role": "user", "content": "hi" }, { "role": "assistant", "content": "hello", "speed": sp }]));
        let s = c.speed.clone().unwrap();
        assert_eq!(s.label(), "52.3 tok/s");
        let d = s.detail();
        assert!(d.contains("Generation: 52.3 tok/s (812 tokens)"), "{d}");
        assert!(d.contains("Prompt processing: 2,140 tok/s (1,830 new tokens)"), "{d}");
        assert!(d.contains("Prompt cache: 6,020 tokens reused (77%)"), "{d}");
        assert!(d.contains("Time to first token: 0.42 s"), "{d}");
        assert!(d.contains("Speculative tokens accepted: 72% (720 of 1,000)"), "{d}");
        assert!(d.contains("2. qwen: prompt - tok/s, generation 55.0 tok/s, cache -"), "{d}");
        // Another chat's reply leaves this one alone.
        assert!(!c.on_event(&json!({ "type": "reply-speed", "sessionId": "other", "speed": sp })));
        // A model or service that reports nothing: "not reported", never 0, and the reply's time as the label.
        let none = json!({ "total": { "requests": 1, "reported": 0, "readTps": null, "writeTps": null, "cachePct": null, "acceptPct": null, "firstTokenMs": 900.0, "wallMs": 4200.0 }, "requests": [] });
        assert!(c.on_event(&json!({ "type": "reply-speed", "sessionId": "main", "speed": none })));
        let s = c.speed.clone().unwrap();
        assert_eq!(s.label(), "4.20 s");
        let d = s.detail();
        assert!(d.contains("Generation: not reported") && d.contains("Prompt cache: not reported"), "{d}");
        assert!(!d.contains("Speculative"), "{d}");
        assert!(d.contains("for 0 of 1 requests"), "{d}");
        assert_eq!(grouped(1234567), "1,234,567");
    }

    #[test]
    fn the_memory_meter_follows_chat_fill_and_the_saved_chat() {
        let mut c = Conversation::new("main", true);
        assert_eq!(c.fill, None);
        c.load_history(&json!([{ "role": "user", "content": "hi" }, { "role": "assistant", "content": "hello", "fill": { "used": 12000, "ctx": 32768 } }]));
        assert_eq!(c.fill, Some(Fill { used: 12000, ctx: 32768 }));
        assert_eq!(c.fill.unwrap().text(), "Chat memory: 12K of 32K (37%)");
        assert!(!c.on_event(&json!({ "type": "chat-fill", "sessionId": "other", "used": 1, "ctx": 2 })));
        assert!(c.on_event(&json!({ "type": "chat-fill", "sessionId": "main", "used": 30000, "ctx": 32768 })));
        assert_eq!(c.fill, Some(Fill { used: 30000, ctx: 32768 }));
        assert_eq!(Fill::from(&json!({ "used": 5, "ctx": 0 })), None);
        assert_eq!(Fill::from(&json!({ "used": 50, "ctx": 10 })), Some(Fill { used: 10, ctx: 10 }));
    }

    #[test]
    fn size_reads_and_writes_only_the_main_chat() {
        assert_eq!(tokens_text(900), "900");
        assert_eq!(tokens_text(32768), "32K");
        assert_eq!(tokens_text(262144), "256K");
        assert_eq!(tokens_text(1048576), "1M");
        let settings = json!({ "sessionCtx": { "normal": 65536, "office": 131072 } });
        assert_eq!(size_from(&settings), Some(65536));
        assert_eq!(size_from(&json!({ "sessionCtx": { "normal": 1000 } })), None);
        assert_eq!(size_body(&settings["sessionCtx"], Some(16384)), json!({ "sessionCtx": { "normal": 16384, "office": 131072 } }));
        assert_eq!(size_body(&settings["sessionCtx"], None), json!({ "sessionCtx": { "office": 131072 } }));
        assert_eq!(size_label(Some(65536)), "Size: 64K");
        assert_eq!(size_label(None), "Size: Auto");
        assert!(size_tip(None, Some(Fill { used: 1, ctx: 32768 })).ends_with("Automatic: Lightsmith picks the size (32K now)."));
    }

    #[test]
    fn the_chat_list_reads_sorts_and_filters() {
        let l = parse_chats(&json!({ "chats": [
            { "id": "a", "title": "Old notes", "messages": 4, "lastTouched": 100, "pinned": false },
            { "id": "b", "title": "Blender scene", "messages": 9, "lastTouched": 300, "pinned": false },
            { "id": "c", "title": "", "messages": 1, "lastTouched": 50, "pinned": true },
            { "title": "no id" } ] }));
        assert_eq!(l.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["c", "b", "a"]);
        assert_eq!(l[0].title, "Untitled chat");
        assert_eq!(filter_chats(&l, "BLENDER sc").len(), 1);
        assert_eq!(filter_chats(&l, "").len(), 3);
        assert_eq!(ago(10 * 60_000, 5 * 60_000), "5 min ago");
        assert_eq!(ago(3 * 86_400_000, 86_400_000), "2 days ago");
        assert_eq!(ago(5, 0), "");
        assert_eq!(ago(3 * 365 * 86_400_000, 1), "2 years ago");
        assert_eq!(new_chat_id(42), "chat-42");
    }

    #[test]
    fn effort_names_keys_and_hints() {
        assert_eq!(Effort::Max.key(), "extreme");
        assert_eq!(Effort::from_key("extreme"), Some(Effort::Max));
        assert_eq!(Effort::High.label(), "High · Magnus");
        assert!(Effort::Max.tip(true).starts_with("In tuning"));
        assert!(!Effort::Medium.tip(false).contains("tuning"));
        for e in Effort::ALL { for solo in [false, true] { assert!(!e.hint(solo).to_lowercase().contains("think"), "the hints say what each level does, not how long it thinks"); } }
    }

    #[test]
    fn attachments_are_checked_and_sent_as_refs() {
        assert!(check_attach("a.PNG", 1000, 0).is_ok());
        assert!(check_attach("a.gif", 1000, 0).unwrap_err().contains("not a PNG"));
        assert!(check_attach("png", 1000, 0).is_err());
        assert!(check_attach("a.jpg", 16_000_000, 0).unwrap_err().contains("15 MB"));
        assert!(check_attach("a.webp", 10, 4).unwrap_err().contains("up to 4"));
        let a = vec![Attachment { id: "0a1b2c3d".into(), name: "x.png".into(), bytes: 5 }];
        assert_eq!(chat_body("main", "hi", Effort::Max, &a), json!({ "sessionId": "main", "text": "hi", "effort": "extreme", "refs": ["0a1b2c3d"] }));
        assert_eq!(chat_body("main", "hi", Effort::Low, &[]), json!({ "sessionId": "main", "text": "hi", "effort": "low" }));
        assert_eq!(queued_line(&json!({ "ahead": 2 })).as_deref(), Some("Queued, 2 ahead."));
        assert_eq!(queued_line(&json!({ "ahead": 0 })), None);
        assert_eq!(size_text(2_400_000), "2.4 MB");
        assert_eq!(size_text(830_000), "830 KB");
    }

    fn turn(c: &mut Conversation, evs: Vec<Value>) { for e in evs { c.on_event(&e); } }

    #[test]
    fn a_reply_with_reasoning_on_goes_in_the_panel_and_the_answer_comes_whole() {
        let mut c = Conversation::new("main", true);
        c.said("weather?", 0);
        turn(&mut c, vec![
            ev(json!({ "type": "start", "sessionId": "main", "turnId": "t1" })),
            ev(json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "Let me look" })),
            ev(json!({ "type": "tool", "sessionId": "main", "turnId": "t1", "name": "web_search", "summary": "Searched the web" })),
            ev(json!({ "type": "tool", "sessionId": "main", "turnId": "t1", "name": "x", "summary": "hat:reviewer" })),
            ev(json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "Sunny, 20 C." })),
        ]);
        let th = &c.thinks["t1"];
        assert_eq!(th.rows.iter().map(|r| (r.kind, r.text.as_str())).collect::<Vec<_>>(),
                   vec![(RowKind::Draft, "Let me look"), (RowKind::Step, "Searched the web"), (RowKind::Draft, "Sunny, 20 C.")]);
        assert_eq!(th.answer(), None, "no answer shown while it's written");
        assert_eq!(c.items(), vec![Item::Msg(0), Item::Think("t1".into())]);
        turn(&mut c, vec![
            ev(json!({ "type": "final", "sessionId": "main", "turnId": "t1", "text": "Sunny, 20 C." })),
            ev(json!({ "type": "steps", "sessionId": "main", "turnId": "t1", "list": [{ "tool": "web_search", "what": "Searched the web", "ok": true, "ms": 1200, "chars": 830 }] })),
            ev(json!({ "type": "done", "sessionId": "main", "turnId": "t1" })),
        ]);
        let th = &c.thinks["t1"];
        assert_eq!(th.answer(), Some("Sunny, 20 C."));
        assert!(th.head(Instant::now(), false).starts_with("Worked for "), "{}", th.head(Instant::now(), false));
        assert!(th.head(Instant::now(), false).ends_with("· 1 step"));
        assert_eq!(trace_line(&th.trace[0]), "Searched the web · 1.2 s · 830 characters back");
        assert_eq!(c.items(), vec![Item::Msg(0), Item::Think("t1".into()), Item::Answer("t1".into())]);
        assert!(!c.busy());
    }

    #[test]
    fn the_models_reasoning_grows_in_the_panel_and_is_never_the_answer_or_a_step() {
        let mut c = Conversation::new("main", true);
        c.said("why?", 0);
        let e = |x: Value| ev(x);
        turn(&mut c, vec![
            e(json!({ "type": "start", "sessionId": "main", "turnId": "t1" })),
            e(json!({ "type": "think-start", "sessionId": "main", "turnId": "t1", "who": "main", "model": "qwen4" })),
            e(json!({ "type": "think", "sessionId": "main", "turnId": "t1", "text": "The user asks " })),
        ]);
        assert!(c.thinks["t1"].head(Instant::now(), false).starts_with("Thinking · "), "{}", c.thinks["t1"].head(Instant::now(), false));
        assert!(c.on_event(&e(json!({ "type": "think", "sessionId": "main", "turnId": "t1", "text": "why." }))), "a piece of reasoning redraws the page");
        turn(&mut c, vec![
            e(json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "Because." })),
            // The review model reasons too: a row of its own.
            e(json!({ "type": "think-start", "sessionId": "main", "turnId": "t1", "who": "reviewer" })),
            e(json!({ "type": "think", "sessionId": "main", "turnId": "t1", "text": "Looks right." })),
            // Another chat's reasoning stays there.
            e(json!({ "type": "think", "sessionId": "other", "turnId": "t9", "text": "elsewhere" })),
            e(json!({ "type": "final", "sessionId": "main", "turnId": "t1", "text": "Because." })),
            e(json!({ "type": "done", "sessionId": "main", "turnId": "t1" })),
        ]);
        let th = &c.thinks["t1"];
        assert_eq!(th.rows.iter().map(|r| (r.kind, r.text.as_str())).collect::<Vec<_>>(),
                   vec![(RowKind::Thought, "The user asks why."), (RowKind::Draft, "Because."), (RowKind::Thought, "Looks right.")]);
        assert_eq!(th.answer(), Some("Because."));
        assert_eq!(th.steps(), 0, "reasoning is not a step");
        assert!(th.head(Instant::now(), false).starts_with("Reasoned for "), "{}", th.head(Instant::now(), false));
        assert_eq!(c.chat.msgs.iter().filter(|m| m.text.contains("Looks right") || m.text.contains("elsewhere")).count(), 0, "reasoning never lands in the chat");
    }

    #[test]
    fn a_long_think_keeps_its_newest_part_and_reasoning_off_shows_none() {
        let mut c = Conversation::new("main", true);
        turn(&mut c, vec![ev(json!({ "type": "start", "sessionId": "main", "turnId": "t1" }))]);
        for _ in 0..3 { c.on_event(&ev(json!({ "type": "think", "sessionId": "main", "turnId": "t1", "text": "a".repeat(THOUGHT_KEEP / 2) + "b" }))); }
        let r = &c.thinks["t1"].rows[0];
        assert_eq!(r.text.chars().count(), THOUGHT_KEEP);
        assert!(r.text.ends_with('b'));
        let mut off = Conversation::new("main", false);
        turn(&mut off, vec![ev(json!({ "type": "start", "sessionId": "main", "turnId": "t1" }))]);
        assert!(!off.on_event(&ev(json!({ "type": "think", "sessionId": "main", "turnId": "t1", "text": "hidden" }))));
        assert!(off.chat.msgs.iter().all(|m| !m.text.contains("hidden")));
    }

    #[test]
    fn with_reasoning_off_the_reply_streams_in_the_chat() {
        let mut c = Conversation::new("main", false);
        c.said("hi", 0);
        turn(&mut c, vec![
            ev(json!({ "type": "start", "sessionId": "main", "turnId": "t1" })),
            ev(json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "Hel" })),
            ev(json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "lo" })),
        ]);
        assert_eq!(c.items(), vec![Item::Msg(0), Item::Msg(1)]);
        assert_eq!(c.chat.msgs[1].text, "Hello");
        assert!(c.busy());
    }

    #[test]
    fn a_turn_stopped_early_answers_with_what_was_written_and_undo_takes_words_back() {
        let mut c = Conversation::new("main", true);
        turn(&mut c, vec![
            ev(json!({ "type": "start", "sessionId": "main", "turnId": "t" })),
            ev(json!({ "type": "token", "sessionId": "main", "turnId": "t", "text": "Partial answer xx" })),
            ev(json!({ "type": "token-undo", "sessionId": "main", "turnId": "t", "chars": 3 })),
            ev(json!({ "type": "done", "sessionId": "main", "turnId": "t" })),
        ]);
        assert_eq!(c.thinks["t"].answer(), Some("Partial answer"));
        assert_eq!(c.thinks["t"].rows[0].text, "Partial answer");
    }

    #[test]
    fn an_empty_final_shows_no_answer_and_other_chats_dont_touch_this_one() {
        let mut c = Conversation::new("main", true);
        assert!(!c.on_event(&json!({ "type": "start", "sessionId": "other", "turnId": "x" })));
        assert!(c.thinks.is_empty());
        turn(&mut c, vec![
            ev(json!({ "type": "start", "sessionId": "main", "turnId": "t" })),
            ev(json!({ "type": "final", "sessionId": "main", "turnId": "t", "text": "  " })),
            ev(json!({ "type": "done", "sessionId": "main", "turnId": "t" })),
        ]);
        assert_eq!(c.thinks["t"].answer(), None);
        assert_eq!(c.items(), vec![Item::Think("t".into())]);
    }

    #[test]
    fn cards_wait_in_the_panel_and_answer_with_the_right_body() {
        let mut c = Conversation::new("main", true);
        turn(&mut c, vec![
            ev(json!({ "type": "start", "sessionId": "main", "turnId": "t" })),
            ev(json!({ "type": "approval", "sessionId": "main", "turnId": "t", "id": "a1", "text": "Run npm test", "command": "npm test", "cwd": "C:/x", "allowAll": true, "today": true })),
        ]);
        assert_eq!(c.thinks["t"].head(Instant::now(), false), "Waiting for your approval");
        assert_eq!(c.items(), vec![Item::Think("t".into()), Item::Msg(1)], "the card stays in the chat");
        // The same card again (a page reconnecting) isn't added twice.
        assert!(!c.on_event(&json!({ "type": "approval", "sessionId": "main", "id": "a1", "text": "Run npm test", "replay": true })));
        let card = c.cards.get_mut("a1").unwrap();
        assert_eq!(card.kind, CardKind::Plain);
        assert_eq!(card.answer_body("yes").0, json!({ "id": "a1", "allow": true }));
        assert_eq!(card.answer_body("all").0, json!({ "id": "a1", "allow": "all" }));
        assert_eq!(card.answer_body("today").1, "Allowed here for today");
        card.text = "not now".into();
        assert_eq!(card.answer_body("no"), (json!({ "id": "a1", "allow": false, "note": "not now" }), "Denied: not now".into()));
        c.on_event(&json!({ "type": "approval-result", "id": "a1", "allowed": true }));
        assert_eq!(c.thinks["t"].rows[0].answered, Some(true));
        assert_eq!(c.cards["a1"].answer.as_deref(), Some("Allowed"));
        c.on_event(&json!({ "type": "done", "sessionId": "main", "turnId": "t" }));
        assert!(c.thinks["t"].head(Instant::now(), false).ends_with("waited for you"));
    }

    #[test]
    fn a_how_to_card_stays_after_the_job_ends_and_answers_with_its_name() {
        let mut c = Conversation::new("main", true);
        turn(&mut c, vec![
            ev(json!({ "type": "start", "sessionId": "main", "turnId": "t" })),
            ev(json!({ "type": "approval", "sessionId": "main", "turnId": "t", "id": "h1", "howto": true, "text": "Save these steps?", "steps": ["Reading the file"], "name": "Tidy notes", "button": "Save how-to" })),
        ]);
        assert_eq!(c.thinks["t"].needs, 0, "a how-to card doesn't hold the job up");
        c.on_event(&json!({ "type": "done", "sessionId": "main", "turnId": "t" }));
        assert_eq!(c.cards["h1"].answer, None, "still open after the job");
        c.load_history(&json!([{ "role": "user", "content": "tidy" }, { "role": "assistant", "content": "Done." }]));
        assert!(c.chat.msgs.iter().any(|m| m.card.as_ref().is_some_and(|k| k.id == "h1")), "kept through the reload");
        let card = c.cards.get_mut("h1").unwrap();
        assert_eq!(card.answer_body("yes"), (json!({ "id": "h1", "allow": true, "note": "" }), "Saved as a how-to: Tidy notes".into()));
        card.text = "Notes".into();
        assert_eq!(card.answer_body("yes").0["note"], json!("Notes"));
        assert_eq!(card.answer_body("no"), (json!({ "id": "h1", "allow": false }), "Not saved".into()));
    }

    #[test]
    fn a_card_left_open_when_its_job_ends_is_closed() {
        let mut c = Conversation::new("main", true);
        turn(&mut c, vec![
            ev(json!({ "type": "start", "sessionId": "main", "turnId": "t" })),
            ev(json!({ "type": "approval", "sessionId": "main", "turnId": "t", "id": "a1", "text": "Run npm test" })),
            ev(json!({ "type": "approval", "sessionId": "main", "turnId": "t", "id": "a2", "text": "Write notes.md" })),
        ]);
        c.on_event(&json!({ "type": "approval-result", "id": "a1", "allowed": true }));
        c.on_event(&json!({ "type": "done", "sessionId": "main", "turnId": "t" }));
        assert_eq!(c.cards["a1"].answer.as_deref(), Some("Allowed"), "an answered card keeps its answer");
        assert_eq!(c.cards["a2"].answer.as_deref(), Some(CLOSED), "no card stays open after its job");
    }

    #[test]
    fn question_row_and_step_cards() {
        let ask = CardState::new(&json!({ "id": "q", "text": "Which?", "ask": { "question": "Which?", "choices": ["Red", "Blue"] } }));
        assert_eq!(ask.kind, CardKind::Ask);
        assert_eq!(ask.answer_body("pick:Blue"), (json!({ "id": "q", "allow": true, "note": "Blue" }), "You chose: Blue".into()));

        let mut rows = CardState::new(&json!({ "id": "r", "text": "Move files", "plan": [
            { "id": "1", "op": "move", "from": "a", "to": "b" }, { "id": 2, "op": "move", "from": "c", "to": "d" },
            { "id": "3", "op": "delete", "from": "e", "to": "", "blocked": "outside your folders" } ] }));
        assert_eq!(rows.kind, CardKind::Rows);
        assert_eq!(rows.picked_rows(), vec!["1", "2"], "blocked rows are never ticked");
        rows.ticks[0].on = false;
        assert_eq!(rows.answer_body("yes"), (json!({ "id": "r", "allow": true, "rows": ["2"] }), "Allowed 1 of 3".into()));

        let mut steps = CardState::new(&json!({ "id": "s", "text": "Tidy up", "together": [
            { "n": 1, "text": "Run the build" }, { "n": 2, "text": "Move files", "plan": [{ "id": "x" }, { "id": "y" }] } ] }));
        assert_eq!(steps.kind, CardKind::Steps);
        assert_eq!(steps.answer_body("yes"), (json!({ "id": "s", "allow": true }), "Allowed all 2".into()));
        steps.step_rows[1][0].on = false;
        assert_eq!(steps.answer_body("yes").0, json!({ "id": "s", "allow": true, "items": [{ "n": 1 }, { "n": 2, "rows": ["y"] }] }));
        steps.step_rows[1][1].on = false;
        assert_eq!(steps.answer_body("yes").0, json!({ "id": "s", "allow": true, "items": [{ "n": 1 }] }), "a step with no rows ticked is left out");

        assert_eq!(CardState::new(&json!({ "id": "m", "text": "Sort mail", "items": [1], "sort": {} })).kind, CardKind::Elsewhere);
    }

    #[test]
    fn a_card_from_another_chat_is_listed_until_answered() {
        let mut c = Conversation::new("main", true);
        c.on_event(&json!({ "type": "approval", "sessionId": "chat-9", "id": "z", "text": "Delete a file" }));
        assert_eq!(c.elsewhere, vec![("chat-9".to_string(), "z".to_string(), "Delete a file".to_string())]);
        assert!(c.cards.is_empty());
        c.on_event(&json!({ "type": "approval-result", "id": "z", "allowed": false }));
        assert!(c.elsewhere.is_empty());
    }

    #[test]
    fn saved_history_puts_drafts_in_a_folded_panel_above_the_answer() {
        let mut c = Conversation::new("main", true);
        c.load_history(&json!([
            { "role": "user", "content": "Fix the build", "at": 1000, "pics": [{ "id": "p" }] },
            { "role": "assistant", "content": "Looking at the log", "step": true, "at": 2000 },
            { "role": "assistant", "content": "", "step": true, "correction": "No file was changed.", "at": 3000 },
            { "role": "assistant", "content": "Fixed: a missing import.", "at": 131000, "steps": [{ "what": "Read the log", "ok": true, "ms": 50, "chars": 10 }, { "what": "Edited main.rs", "ok": true }] },
            { "role": "user", "content": "thanks", "at": 140000 },
            { "role": "assistant", "content": "", "correction": "Nothing was said." },
            { "role": "user", "content": "old", "forgotten": true }
        ]));
        let kinds: Vec<_> = c.chat.msgs.iter().map(|m| (m.kind.clone(), m.text.as_str())).collect();
        assert_eq!(kinds, vec![(Kind::You, "Fix the build"), (Kind::Bob, "Fixed: a missing import."), (Kind::You, "thanks"), (Kind::Problem, "Nothing was said.")]);
        assert_eq!(c.pics.get(&0), Some(&1));
        let th = &c.thinks[&c.chat.msgs[1].turn];
        assert!(!th.live && th.done);
        assert_eq!(th.rows.iter().map(|r| r.kind).collect::<Vec<_>>(), vec![RowKind::Draft, RowKind::Fix]);
        assert_eq!(th.head(Instant::now(), false), "Worked for 2m 10s · 2 steps");
        assert_eq!(c.items(), vec![Item::Msg(0), Item::Think(c.chat.msgs[1].turn.clone()), Item::Msg(1), Item::Msg(2), Item::Msg(3)]);
        // Off: drafts are plain lines in the chat.
        let mut off = Conversation::new("main", false);
        off.load_history(&json!([{ "role": "user", "content": "a" }, { "role": "assistant", "content": "draft", "step": true }, { "role": "assistant", "content": "b" }]));
        assert_eq!(off.chat.msgs.iter().map(|m| m.kind.clone()).collect::<Vec<_>>(), vec![Kind::You, Kind::Step, Kind::Bob]);
    }

    #[test]
    fn another_window_changing_the_chat_asks_for_a_reload_and_gaming_locks_effort() {
        let mut c = Conversation::new("main", true);
        assert!(!c.on_event(&json!({ "type": "rewound", "sessionId": "other" })));
        assert!(c.on_event(&json!({ "type": "rewound", "sessionId": "main", "id": "m1" })));
        assert!(c.reload);
        c.on_event(&json!({ "type": "gaming-lock", "on": true }));
        assert_eq!(c.gaming, Some(true));
    }

    #[test]
    fn a_password_box_outlives_the_reload_after_the_answer_and_stays_out_of_the_messages() {
        let mut c = Conversation::new("main", true);
        let ev = |id: &str, items: serde_json::Value| json!({ "type": "secret-note", "sessionId": id, "title": "Your new password", "items": items, "note": "Not saved." });
        assert!(!c.on_event(&ev("other", json!(["a"]))) && !c.on_event(&ev("main", json!([]))));
        assert!(c.on_event(&ev("main", json!(["k7$Qz"]))));
        c.load_history(&json!([{ "role": "user", "content": "a password please" }, { "role": "assistant", "content": "It's in the box." }]));
        assert_eq!(c.secrets, vec![Secret { title: "Your new password".into(), items: vec!["k7$Qz".into()], note: "Not saved.".into() }]);
        assert!(!c.chat.msgs.iter().any(|m| m.text.contains("k7$Qz")));
    }

    #[test]
    fn the_message_menu_offers_what_applies() {
        let mut c = Conversation::new("main", true);
        c.load_history(&json!([
            { "role": "user", "id": "u1", "content": "first" },
            { "role": "assistant", "id": "b1", "content": "one" },
            { "role": "user", "id": "u2", "content": "second", "versions": [{ "text": "secnd" }] },
            { "role": "assistant", "id": "b2", "content": "two", "edited": 1700000000000u64 },
            { "role": "assistant", "content": "no id" }
        ]));
        assert_eq!(c.meta[&2].versions, vec!["secnd"]);
        assert!(c.meta[&3].edited && !c.meta[&1].edited);
        assert_eq!(c.latest_answer(), Some(4));
        assert_eq!(c.menu(4, true), vec![MenuAct::Copy, MenuAct::ReadAloud], "no id: nothing to change");
        assert_eq!(c.menu(3, false), vec![MenuAct::Copy, MenuAct::Edit, MenuAct::Delete, MenuAct::SaveTest, MenuAct::SaveLesson], "not the latest: no Try again");
        assert_eq!(c.menu(2, true), vec![MenuAct::Copy, MenuAct::Edit, MenuAct::Delete]);
        c.chat.msgs.pop();
        assert_eq!(c.menu(3, false), vec![MenuAct::Copy, MenuAct::TryAgain, MenuAct::Edit, MenuAct::Delete, MenuAct::SaveTest, MenuAct::SaveLesson]);
        c.on_event(&json!({ "type": "stuck", "sessionId": "main" }));
        assert!(c.menu(3, false).contains(&MenuAct::TryHarder));
        c.on_event(&json!({ "type": "turn-changed", "sessionId": "main", "askId": "u1" }));
        assert!(c.menu(0, false).contains(&MenuAct::UndoChanges));
        c.redo_on = false;
        assert_eq!(c.menu(3, false), vec![MenuAct::Copy, MenuAct::SaveTest, MenuAct::SaveLesson]);
        c.on_event(&json!({ "type": "start", "sessionId": "main", "turnId": "t9" }));
        assert!(!c.stuck);
        assert_eq!(c.menu(0, false), vec![MenuAct::Copy], "nothing changes while a reply is written");
        c.on_event(&json!({ "type": "done", "sessionId": "main", "turnId": "t9" }));
        assert!(c.reload, "a finished turn is loaded again for its ids");
    }

    #[test]
    fn replies_are_read_without_markdown_or_code() {
        assert_eq!(speak_text("## Result\n\nThe **build** passes. See [the log](http://x/y).\n\n- `cargo test` ran\n\n```rust\nfn main() {}\n```\nDone."),
                   "Result\nThe build passes. See the log.\ncargo test ran\nCode omitted.\nDone.");
        assert_eq!(speak_body("hi")["text"], "hi");
    }

    #[test]
    fn redo_bodies() {
        assert_eq!(redo_body("main", None, None), json!({ "sessionId": "main" }));
        assert_eq!(redo_body("main", Some("u2"), Some("fixed")), json!({ "sessionId": "main", "id": "u2", "text": "fixed" }));
        assert_eq!(resend_body("main", &json!({ "id": "u2", "text": "fixed", "edited": true }), Effort::Medium),
                   json!({ "sessionId": "main", "text": "fixed", "redo": "edit", "effort": "medium" }));
        assert_eq!(resend_body("main", &json!({ "text": "hi", "edited": false }), Effort::High)["redo"], "again");
    }

    #[test]
    fn the_head_line_turns_while_working_and_plain_mode_keeps_one() {
        let mut t = Think::live();
        let start = t.started.unwrap();
        assert!(t.head(start, false).starts_with("Working · 0s"));
        assert!(t.head(start + Duration::from_millis(4100), false).starts_with("Reading the request"));
        assert!(t.head(start + Duration::from_millis(4100), true).starts_with("Working · 4s"));
        t.done = true; t.took = Some(Duration::from_secs(45));
        assert_eq!(t.head(start, false), "Reasoned for 45s");
        assert_eq!(took_text(Duration::from_secs(3780)), "1h 3m");
    }

    #[test]
    fn job_receipt_clock_and_file_links() {
        let mut c = Conversation::new("main", true);
        c.load_history(&json!([
            { "role": "user", "content": "Add the dates to my notes" },
            { "role": "assistant", "content": "Added them.", "receipt": [
                { "kind": "page", "what": "Read", "url": "https://a.example/f" },
                { "kind": "file", "what": "Wrote", "path": "/home/me/notes.md", "undo": "abc123def456" },
                { "kind": "file", "what": "Created", "path": "/home/me/f.md" },
                { "kind": "other" } ] }
        ]));
        let r = &c.receipts[&1];
        assert_eq!(r.len(), 3);
        assert_eq!(r[1], ReceiptItem { kind: "file".into(), what: "Wrote".into(), text: "/home/me/notes.md".into(), undo: "abc123def456".into() });
        assert_eq!(receipt_summary(r), "2 files changed, 1 page read");
        // The time bar comes and goes with this chat's job.
        assert!(c.on_event(&json!({ "type": "job-clock", "sessionId": "main", "startedAt": 1000, "endsAt": 601_000 })));
        assert_eq!(c.clock, Some((1000, 601_000)));
        c.on_event(&json!({ "type": "job-clock", "sessionId": "other", "done": true }));
        assert!(c.clock.is_some());
        c.on_event(&json!({ "type": "job-clock", "sessionId": "main", "done": true }));
        assert_eq!(c.clock, None);
        assert_eq!((clock_text(601_000, 1000), clock_text(601_000, 560_000), clock_text(601_000, 700_000)), ("10 minutes left for this job".into(), "Under a minute left for this job".into(), "Time is up for this job".into()));
        // file:line links, outside code only.
        assert_eq!(file_lines("see /home/me/app/src/main.js:42 and C:\\work\\app\\main.py:7:3."), vec![(4, 31, "/home/me/app/src/main.js".into(), 42), (36, 59, "C:\\work\\app\\main.py".into(), 7)]);
        assert!(file_lines("at 10:30 in notes.md:4 or /etc:2 or https://x.example/a.js:3").is_empty());
        assert_eq!(link_file_lines("Look at /home/me/app/main.rs:12 now", "vscode"), "Look at [/home/me/app/main.rs:12](<vscode://file//home/me/app/main.rs:12>) now");
        assert_eq!(link_file_lines("```\n/home/me/app/main.rs:12\n```", "vscode"), "```\n/home/me/app/main.rs:12\n```");
        assert_eq!(link_file_lines("C:\\a\\b.py:3", "system"), "[C:\\a\\b.py:3](<file:///C:/a/b.py>)");
    }

    #[test]
    fn an_offer_card_outlives_its_turn_until_it_is_answered() {
        let mut c = Conversation::new("main", true);
        c.on_event(&json!({ "type": "start", "sessionId": "main", "turnId": "t" }));
        let card = json!({ "type": "offer-rent", "id": "r1", "sessionId": "main", "turnId": "t", "rental": { "name": "Big one", "service": "Lambda (a machine by the minute)", "plain": true, "noTimer": true, "cardsText": "24 GB card" }, "est": "about $0.31", "price": "about $0.75 an hour", "why": "", "startMinutes": 5, "blocked": "", "carryOn": true });
        assert!(c.on_event(&card));
        assert!(!c.on_event(&card), "shown once");
        assert!(!c.on_event(&json!({ "type": "offer-rent", "id": "r2", "sessionId": "other" })), "a card for another chat isn't shown here");
        c.on_event(&json!({ "type": "done", "sessionId": "main", "turnId": "t" }));
        assert!(c.reload && c.cards["r1"].answer.is_none());
        c.load_history(&json!([{ "role": "user", "content": "hi" }]));
        assert_eq!(c.chat.msgs.last().unwrap().kind, Kind::Card);
        let o = offer_of(&card).unwrap();
        assert_eq!(o.text, "Run this on Big one through Lambda (a machine by the minute)? It costs money: about $0.31.");
        assert_eq!((o.warn.len(), o.blocked.as_str(), o.yes.as_str()), (2, "", "Hire it"));
        c.cards.get_mut("r1").unwrap().answer = Some("Hired".into());
        c.load_history(&json!([{ "role": "user", "content": "hi" }]));
        assert_eq!(c.chat.msgs.len(), 1, "an answered offer goes with the next load");
    }

    #[test]
    fn offers_say_what_one_press_does() {
        let o = offer_of(&json!({ "type": "offer-setup", "kind": "download", "items": [{ "name": "FLUX" }, { "name": "VAE" }], "size": "9 GB", "say": "make pictures", "short": 3, "carryOn": true })).unwrap();
        assert_eq!((o.text.as_str(), o.blocked.as_str()), ("Download FLUX and VAE (about 9 GB) to make pictures?", "Not enough disk space: free about 3 GB first."));
        let sw = json!({ "type": "offer-setup", "kind": "switch", "name": "Web search", "what": "look things up on the internet", "where": "Settings, Tools", "carryOn": true });
        assert_eq!(offer_of(&sw).unwrap().lines[0], "The model can then look things up on the internet.");
        assert_eq!(offer_done(&sw, &json!({ "ok": true, "done": "switch" })).unwrap(), "Switched on \"Web search\". Carrying on with your request.");
        assert_eq!(offer_done(&sw, &json!({ "ok": false, "why": "Too old." })).unwrap_err(), "Too old.");
        assert_eq!((offer_route(&sw), offer_route(&json!({ "type": "offer-rent" }))), ("/api/setup/answer", "/api/rent/answer"));
    }

    #[test]
    fn rented_machines_say_what_they_do_and_cost() {
        let mut c = Conversation::new("main", false);
        c.on_event(&json!({ "type": "rent", "action": "slot", "rental": "Big one" }));
        assert_eq!(c.rented, "Big one");
        assert!(!c.on_event(&json!({ "type": "rent", "action": "tick", "usd": "$1" })));
        c.on_event(&json!({ "type": "rent", "action": "stop", "service": "RunPod", "minutes": 3, "usd": "$0.10", "stopped": true, "why": "the job is done" }));
        assert_eq!(c.chat.msgs.last().unwrap().text, "Stopped the rented machine on RunPod after 3 minutes, about $0.10: the job is done.");
        c.on_event(&json!({ "type": "rent", "action": "leftover", "machines": [{ "service": "RunPod", "id": "p1", "perHour": 0.7 }] }));
        let m = c.chat.msgs.last().unwrap();
        assert_eq!((m.kind.clone(), m.text.as_str()), (Kind::Problem, "A rented machine is still running from before: RunPod p1 (about $0.70 an hour). Stop it in Settings, Rented GPUs."));
        c.rent_on = true;
        c.on_event(&json!({ "type": "rent", "action": "slot", "rental": "" }));
        assert!(!c.rent_on, "no rental, no switch");
    }

    #[test]
    fn a_card_nobody_answered_is_not_a_denial_and_decisions_come_back_with_the_chat() {
        let mut c = Conversation::new("main", true);
        c.on_event(&json!({ "type": "start", "sessionId": "main", "turnId": "t" }));
        for id in ["a1", "a2"] { c.on_event(&json!({ "type": "approval", "sessionId": "main", "turnId": "t", "id": id, "text": "Run it" })); }
        c.on_event(&json!({ "type": "approval-result", "id": "a1", "allowed": false, "unanswered": true }));
        c.on_event(&json!({ "type": "approval-result", "id": "a2", "allowed": false }));
        assert_eq!(c.cards["a1"].answer.as_deref(), Some(LEFT));
        assert_eq!(c.cards["a2"].answer.as_deref(), Some("Denied"));
        c.load_history(&json!([{ "role": "user", "content": "hi" }, { "role": "assistant", "content": "Done.", "decisions": [{ "pick": "Used PNG", "others": "JPEG", "why": "", "change": "" }, { "pick": " " }] }]));
        assert_eq!(c.decisions[&1], vec![Decision { pick: "Used PNG".into(), others: "JPEG".into(), ..Default::default() }]);
    }

    #[test]
    fn stopping_a_walk_through_says_how_far_it_got() {
        let mut c = CardState::new(&json!({ "id": "w", "walk": { "title": "x", "steps": [{ "n": 1, "do": "a", "ask": "Name" }, { "n": 2, "do": "b" }] } }));
        c.text = "Sam's".into();
        assert_eq!(c.walk_done(), WalkNext::Stay);
        assert_eq!((c.walk.at, c.text.as_str()), (1, ""));
        c.walk_back();
        assert_eq!((c.walk.at, c.text.as_str()), (0, "Sam's"), "what was typed is still there");
        c.walk_done();
        let (b, words) = c.answer_body("no");
        assert_eq!((words.as_str(), b["allow"] == true), ("Stopped after 1 of 2 steps", true));
        assert!(b["note"].as_str().unwrap().contains("\"stopped\":true"));
    }
}
