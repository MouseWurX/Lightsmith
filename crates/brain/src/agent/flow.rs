// The steps of one turn, in Node's order, and the request each step sends (brain-turns.js run, brain-run-on.js runOn,
// moot.js runMoot, solo-effort.js soloRun, brain-hats.js wearHat). What the model answers and what each tool gives
// back come in from a `Driver`: a recorded `Script` in the prompt test, or the live loop (live.rs), which streams the
// model's answers, runs the tools and says each step on the events stream. This file itself runs no tool and talks to
// no server.
//
// Prefix stability: the system prompt and the tool list are worked out once per run of the loop and stay the same at
// every step; the time, the "Right now" line and the Effort line go in the turn note before the user's message, and
// per-step notes (Max's step notes, "Where we are") go at the tail.

use super::hats::{self, looks_right};
use super::loop_help;
use super::pictures;
use super::{chats, done_loop, facts, guards, jsre, run_tools};
use crate::js;
use std::collections::HashMap;
use super::prompt::{self, js_len};
use super::request::{self, family_of, Ask, Think};
use super::tools::{self, Groups};
use super::{check_settings, is_true, stop_plainly, unsupported, who, words, Built, Effort, Env};
use serde_json::{json, Value};

/// The chat memory the Low chat brain is loaded with on a brain file whose own length can't be read (fitCtx; the
/// recordings' brain files are stand-ins). A brain loaded with a size sends it as max_tokens.
pub const LOW_CTX: u64 = 32768;

/// What an older tool result of a turn too big for the chat memory says instead (Turn::fit_memory).
pub const SET_ASIDE: &str = "(This result was set aside to fit the chat memory. Run the tool again if it is still needed.)";

/// One brain (Bob's Dec 4 bug "needless brain swaps", designed out): the main brain does every step at every Effort,
/// and the engine never loads it again just to change its chat memory size. A step asks for a size only when the
/// brain isn't held yet, and then the chat brain's own size (the chat memory Size setting, `sessionCtx.normal`, else
/// LOW_CTX), which the wake after a job uses too, so a Medium job, its review and the next Low message all run on the
/// one load. `held` is whether the engine holds the main brain now. None means One brain is off: the step asks what
/// its Effort asks (Node's way).
pub fn one_brain_ctx(cfg: &Value, held: bool) -> Option<Option<u64>> {
    if !is_true(cfg, "/oneBrain") {
        return None;
    }
    Some(if held { None } else { Some(chat_ctx(cfg)) })
}

/// The size a Low step and the wake after a job load the chat brain with when One brain is off: the Size setting
/// (`sessionCtx.normal`) when it is set, else LOW_CTX as Node does (fitCtx). Without this, Size changed nothing
/// for Low messages.
pub fn low_ctx(cfg: &Value) -> u64 {
    cfg.pointer("/sessionCtx/normal").and_then(Value::as_u64).filter(|n| crate::status::CTX_CHOICES.contains(&(*n as i64))).unwrap_or(LOW_CTX)
}

/// low_ctx for the brain the step runs on: with no Size picked, a long coder (sessions.js brainDefaults: Qwen3.6 35B)
/// gets its long chat memory, 262,144 (131,072 for a squeezed "-q3" file), as every copy on it does, so a hand-off to
/// another copy on the same file never reloads it.
pub fn low_ctx_for(cfg: &Value, model: &str) -> u64 {
    let picked = cfg.pointer("/sessionCtx/normal").and_then(Value::as_i64).is_some_and(|n| crate::status::CTX_CHOICES.contains(&n));
    if !picked && long_coder(model) {
        return crate::place::auto_cap(cfg, model, if jsre::test(r"[-_]q3\b", "i", model) { 131072 } else { 262144 });
    }
    low_ctx(cfg)
}

/// The chat memory a Low step loads the brain with in the session now (sessions.js sessionCtx): Normal's Size (or a
/// long coder's own, low_ctx_for), or the session's own (Office 64K, Coding the engine's default).
pub fn session_low_ctx(cfg: &Value, model: &str) -> Option<u64> {
    if crate::status::current_session(cfg)["id"] == "normal" {
        return Some(low_ctx_for(cfg, model));
    }
    crate::status::model_for(cfg, "bob").2.and_then(|c| u64::try_from(c).ok())
}

/// The size a Medium or higher step loads the chat model with when it isn't loaded yet: the one a Low step and the
/// load after a job use, so the first answer isn't followed by a second load at another size (seen on a real PC:
/// 32K for the answer, then 256K seconds later). None leaves it to the engine's default: the model is loaded already,
/// it isn't the chat's model, a size was set by hand for the engine, or the two sizes are the same.
pub fn first_ctx(cfg: &Value, model: &str, held: bool) -> Option<u64> {
    if held || js::truthy(cfg.pointer("/llamacpp/ctx")) || crate::status::model_for(cfg, "bob").0 != model {
        return None;
    }
    session_low_ctx(cfg, model).filter(|c| *c != LOW_CTX)
}

/// The chat brain's size: a size picked for it by hand (picked_ctx), else what `status::model_for` gives the main
/// brain, else LOW_CTX.
pub fn chat_ctx(cfg: &Value) -> u64 {
    let model = cfg.pointer("/models/bob").and_then(Value::as_str).unwrap_or("");
    picked_ctx(cfg, model).unwrap_or_else(|| crate::status::model_for(cfg, "bob").2.and_then(|c| u64::try_from(c).ok()).filter(|c| *c > 0).unwrap_or(LOW_CTX))
}

/// model-ctx.js pickedCtx: the chat memory size picked for this brain by hand (Settings, Brains, or the Lab's context
/// picker, with brainCtxOn), which wins for every step that brain runs, so one load serves them all. The sizes the
/// model can't take, and stretched ones that won't fit this computer, are already settled in the settings a job reads
/// (place.rs settle_picks).
pub fn picked_ctx(cfg: &Value, model: &str) -> Option<u64> {
    if !is_true(cfg, "/brainCtxOn") || model.is_empty() {
        return None;
    }
    let v = cfg.get("brainCtx")?.get(model)?.as_u64()?;
    crate::place::all_ctx().any(|c| c == v).then_some(v)
}
/// solo-effort.js REVIEW_STEPS: the steps one of his own reviews may take to read and look things up. A High or Max job
/// itself has no count of replies or reviews (Bob #501: SOLO_CALLS and SOLO_ROUNDS are gone; done_loop.rs ends it).
const REVIEW_STEPS: usize = 6;

/// hat-repeat.js HAT_REPEAT_STOP (Bob PR 513), in plain words: a helper asked for the same call three times with nothing
/// changed in between, so its part stopped.
const HAT_REPEAT_STOP: &str = "(The same call came three times with nothing changed in between, so this part stopped here.)";

/// The clock as Bob reads it (brain.js now): en-CA, long weekday and month, with the zone after it.
#[derive(Debug, Clone)]
pub struct Clock {
    /// Milliseconds since 1970 at the first request.
    pub start_ms: i64,
    /// How far it moves with each request sent (the recorder's mock moves it; 0 for a still clock).
    pub step_ms: i64,
    /// Requests sent so far.
    pub sent: i64,
    /// The time zone Bob names (the "timeZone" setting, or the computer's).
    pub zone: String,
    /// Minutes ahead of UTC in that zone (Env::zone_offset at the turn's start); None for a recorded clock, which
    /// only takes a UTC name.
    pub offset: Option<i64>,
}

impl Clock {
    pub fn text(&self) -> Built<String> {
        let off = match self.offset {
            Some(o) => o,
            None if crate::days::utcish(&self.zone) => 0,
            None => return unsupported(format!("the clock in the {} time zone with no computer to read it from", self.zone)),
        };
        let ms = self.start_ms + self.step_ms * self.sent;
        Ok(format!("{} ({})", en_ca(ms + off * 60_000), zone_label(&self.zone, off)))
    }

    /// tools.js today: YYYY-MM-DD in Bob's time zone now, when `want` (a setting that reads the day is on); "" otherwise,
    /// so a recorded clock outside UTC is only refused where the day is needed.
    pub fn today_if(&self, want: bool) -> Built<String> {
        if !want {
            return Ok(String::new());
        }
        let off = match self.offset {
            Some(o) => o,
            None if crate::days::utcish(&self.zone) => 0,
            None => return unsupported(format!("the clock in the {} time zone with no computer to read it from", self.zone)),
        };
        Ok(super::run_tools::ymd(self.start_ms + self.step_ms * self.sent + off * 60_000))
    }
}

/// The zone as the clock line names it. A computer whose zone has no name Lightsmith can read (Windows reports none,
/// so it counts as UTC) but whose clock is off UTC is named by its offset, such as "UTC-06:00", so the line never
/// says UTC beside a local time.
pub fn zone_label(zone: &str, off: i64) -> String {
    if off == 0 || !crate::days::utcish(zone) {
        return zone.to_string();
    }
    format!("UTC{}{:02}:{:02}", if off < 0 { '-' } else { '+' }, off.abs() / 60, off.abs() % 60)
}

/// Intl.DateTimeFormat('en-CA', { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric', hour: 'numeric',
/// minute: '2-digit' }) in UTC: "Saturday, March 14, 2026 at 9:26 a.m.". ICU's own spacing differs between versions;
/// this is what the recordings' Node wrote (plain spaces).
pub fn en_ca(ms: i64) -> String {
    const DAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let days = ms.div_euclid(86_400_000);
    let mins = ms.rem_euclid(86_400_000) / 60_000;
    // days to a civil date (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let (h, mi) = (mins / 60, mins % 60);
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    format!("{}, {} {d}, {y} at {h12}:{mi:02} {}", DAYS[days.rem_euclid(7) as usize], MONTHS[(m - 1) as usize], if h < 12 { "a.m." } else { "p.m." })
}

/// What the model says and what the tools give back, in order: the replies (`{ content }` or `{ tool_calls: [{ id,
/// name, arguments }] }`), and the tool results by call id (the turn's saved chat holds them).
pub struct Script<'a> {
    pub replies: &'a [Value],
    pub next: usize,
    pub results: Vec<Value>,
}

impl Script<'_> {
    /// The next reply as Bob keeps it in the chat: content, and calls with their arguments as objects. When the
    /// script runs out the recorder's mock answers "All done.".
    fn reply(&mut self) -> Value {
        let r = self.replies.get(self.next).cloned().unwrap_or_else(|| json!({ "content": "All done." }));
        self.next += 1;
        match r.get("tool_calls").and_then(Value::as_array) {
            Some(calls) => json!({
                "role": "assistant",
                "content": r.get("content").and_then(Value::as_str).unwrap_or(""),
                "tool_calls": calls.iter().enumerate().map(|(i, c)| json!({ "id": c.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or(format!("mock_{i}")), "function": { "name": c["name"], "arguments": c.get("arguments").cloned().unwrap_or(json!({})) } })).collect::<Vec<_>>()
            }),
            None => json!({ "role": "assistant", "content": r.get("content").and_then(Value::as_str).unwrap_or("") }),
        }
    }
    /// A call's result as the saved chat holds it: the loop's own lines (hints, the other-route note) are already in.
    fn result(&self, call: &Value) -> Built<Ran> {
        let id = call["id"].as_str().unwrap_or("");
        // A call the app made itself (a link opened first) has no id: its result is the message after the newest such
        // call in the saved chat.
        let own = || {
            let at = self.results.iter().rposition(|m| m["role"] == "assistant" && m["tool_calls"].as_array().is_some_and(|c| c.len() == 1 && c[0].get("id").is_none() && c[0]["function"] == call["function"]))?;
            self.results.get(at + 1).filter(|m| m["role"] == "tool")
        };
        let found = if call.get("id").is_none() { own() } else { self.results.iter().find(|m| m["role"] == "tool" && m.get("tool_call_id").and_then(Value::as_str) == Some(id)) };
        let Some(m) = found else {
            return unsupported(format!("a tool result for call {id} that the script doesn't have"));
        };
        let text = m.get("content").and_then(Value::as_str).unwrap_or("").to_string();
        let ok = m.get("ok").and_then(Value::as_bool);
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        let err = text.starts_with("Error:");
        // ask_cloud's answer ends the turn, unless the card said no or the call failed (tools.js endsTurn).
        let ends_turn = name == "ask_cloud" && !err && !text.starts_with("The user said no");
        Ok(Ran {
            action: Some(guards::Action::new(name, &args, ok.unwrap_or(true) && !err, &text)),
            seen: (!err).then(|| text.clone()),
            text,
            ok,
            hinted: false,
            whole: true,
            ends_turn,
        })
    }
}

/// One tool run as the loop gets it back (brain-tool-runs.js runTool's result).
#[derive(Debug, Clone, Default)]
pub struct Ran {
    /// What goes back to the brain.
    pub text: String,
    /// Whether it worked, when that is known (toolMessage's ok: left out for a card's no, for instance).
    pub ok: Option<bool>,
    /// The tool's own error already says what to try (no errorHint after it).
    pub hinted: bool,
    /// The text is whole as the saved chat holds it (a replay): the loop adds no hint or note to it.
    pub whole: bool,
    /// The run in the turn's record (handoff.js Ledger.action), when it went in.
    pub action: Option<guards::Action>,
    /// The result in full for the record checks (ctx.seen), when it wasn't an error.
    pub seen: Option<String>,
    /// The tool's answer was already shown and ends the turn (a tool's endsTurn: ask_specialist).
    pub ends_turn: bool,
}

/// The answer on Max's plan card (solo-effort.js card: { go }, { no } or { change }).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanPick {
    Go,
    No,
    /// The change typed on the card.
    Change(String),
}

/// Where a saved message keeps the turn note it was sent with, and the entries that note shows.
pub const NOTE: &str = "turnNote";
pub const NOTE_SHOWS: &str = "noteShows";

/// Where the answers and tool results of a turn come from.
pub trait Driver {
    /// The model's answer to one request (`body`, exactly as sent), as Bob keeps it in the chat: content, and calls
    /// with their arguments as objects. `review` is the reviewer copy's request (brain-hats.js wearHat).
    fn reply(&mut self, body: &Value, review: bool) -> Built<Value>;
    /// One tool call run (brain-tool-runs.js runTool). `msgs` is the job's chat.
    fn tool(&mut self, call: &Value, msgs: &[Value]) -> Built<Ran>;
    /// The tool groups the turn has just before a call runs (ctx.loaded: use_tools says what it adds against them).
    fn groups_now(&mut self, _loaded: &[String]) {}
    /// What the turn has painted so far (brain-making.js ctx.painted), for the quick hand-back.
    /// The message asks to change a picture (ctx.wantsEdit), and the one from a moment ago it means (ctx.editFrom).
    fn editing(&mut self, _wants: bool, _from: Option<String>) {}
    fn painted(&self) -> super::making::Painted {
        super::making::Painted::default()
    }
    /// Before a reply's calls run: two or more that need an OK go on one card first (together.js askTogether).
    /// plan.js planGate: Some(text) holds every call of the reply (each gets the text back).
    fn plan_gate(&mut self, _calls: &[Value]) -> Built<Option<String>> {
        Ok(None)
    }
    /// solo-effort.js card: with "Plan before big jobs" on, Max's checked plan goes on the plan card and waits for the
    /// answer. Go ahead when no card can be shown here (Node: no ctx to show it in).
    fn solo_plan_card(&mut self, _steps: &[String]) -> Built<PlanPick> {
        Ok(PlanPick::Go)
    }
    /// hand-off-promise.js: the Switch it on card for a Hand that is off (brain-setup-offers.js offerSetup, quiet).
    /// The switch's name when a card went up.
    fn offer_hand(&mut self, _need: &str) -> Built<Option<String>> {
        Ok(None)
    }
    /// The answer says it doesn't know: what the app finds when it looks again, as a note to answer from, and whether the
    /// note asks for a web search. None when all there is was looked through in this `turn`, or it isn't a question.
    fn look_again(&mut self, _turn: &[Value]) -> Option<(String, bool)> {
        None
    }
    /// The answer `said` names things that neither the library's note nor the chat (`msgs`, the turn from `turn_start`) has,
    /// and nothing was looked up: what to send back.
    fn made_up(&mut self, _said: &str, _msgs: &[Value], _turn_start: usize) -> Option<String> {
        None
    }
    fn together(&mut self, _calls: &[Value]) -> Built<()> {
        Ok(())
    }
    /// A copy took part of the job (brain-hats.js runHat): its step in Tasks, and Bob's status line says so.
    fn hat_start(&mut self, _task: &str) {}
    /// The copy handed back (or failed).
    fn hat_end(&mut self, _ok: bool) {}
    /// A tool the turn runs itself (ask_specialist) is starting: its line in the chat (brain-tool-runs.js runTool).
    fn own_tool_start(&mut self, _call: &Value) -> Built<()> {
        Ok(())
    }
    /// That tool is done: its step in "How I got here".
    fn own_tool_end(&mut self, _call: &Value, _text: &str, _ok: bool) {}
    /// The switches offered on a Set it up card in the last 2 hours (brain-setup-offers.js pendingSwitches; still-off
    /// is checked by the caller against the settings).
    fn pending(&self) -> Vec<String> {
        Vec::new()
    }
    /// The user's message is going into the chat (Node gives it a time and an id and says "asked").
    fn asked(&mut self, _user: &mut Value) {}
    /// The pictures attached to this job's message: their entries on the reference shelf (brain-turns.js pics).
    fn pics(&self) -> Vec<Value> {
        Vec::new()
    }
    /// A picture's bytes as base64 (refs.js base64), or None when its file is gone.
    fn pic_base64(&self, _r: &Value) -> Option<String> {
        None
    }
    /// The eyes brain is describing the picture named (None: done): its load line names its slot, and the status line
    /// says which picture it looks at.
    fn looking(&mut self, _name: Option<&str>) {}
    /// The eyes brain saw a picture: its words are kept on the shelf (refs.js setSeen).
    fn seen(&mut self, _id: &str, _text: &str) {}
    /// Whether a brain can see pictures (llamacpp.js hasVision: a picture reader and vision not switched off).
    fn sees(&self, _model: &str) -> bool {
        false
    }
    /// A reply with words in it is in the chat: Node gives it an id and a time and says "said" (the window's bubble).
    fn said(&mut self, _msg: &mut Value) {}
    /// An event the loop says on the events stream (a correction, a token, an announce, "stuck").
    fn event(&mut self, _ev: Value) {}
    /// Borrow a brain wants this job's replies thought on another device: true when this driver can ask them
    /// (live.rs, through mesh_lend.rs); false and the reply is thought here.
    fn borrow(&mut self) -> bool {
        false
    }
    /// Whether a file is there (verify.js afterTurn: "saved at C:\x.txt" is checked on the computer).
    fn exists(&self, _path: &str) -> bool {
        false
    }
    /// Quarantine (quarantine.js noteStrike): an honesty correction this turn counts toward "kept saying it did
    /// things that never ran".
    fn strike(&mut self, _detail: &str) {}
    /// quarantine.js maybeAsk: when something has tripped, the card now. True when the user quarantined.
    fn maybe_ask(&mut self) -> Built<bool> {
        Ok(false)
    }
    /// quarantine.js flagFromReviewer, then maybeAsk: the review's "Quarantine:" line. True when quarantined.
    fn review_flag(&mut self, _review: &str) -> Built<bool> {
        Ok(false)
    }
    /// quarantine.js copyHeld: a helper in quarantine takes no job; the words the job gets instead.
    fn copy_held(&self, _hat: &str) -> Option<String> {
        None
    }
    /// Tools set aside this job after failing five times in a row (retry.js ToolStrikes).
    fn struck(&self) -> Vec<String> {
        Vec::new()
    }
    /// Stop was pressed: the loop ends before its next step (brain-run-on.js, item 244).
    fn stopped(&self) -> bool {
        false
    }
    /// "Stop after this step" (a wrap word, or the Tasks button): no more tools, he wraps up (job.stopAfter).
    /// job-helps.js timeCheck at the top of a step: Ok(true) when the job's time limit is used up and no more time was
    /// given (Bob wraps up).
    fn time_check(&mut self) -> Built<bool> {
        Ok(false)
    }
    /// Jobs, Steer mid-job, and Quick brain sees the job: the notes for this job since its last step, taken once, and
    /// whether every one was typed in its chat (not passed along by the app for the Quick brain).
    fn take_notes(&mut self) -> (Vec<String>, bool) {
        (Vec::new(), true)
    }
    /// The clock, for the time an edited message was changed (Date.now()).
    fn now_ms(&self) -> i64 {
        0
    }
    /// Quick follow-ups in long chats: every tool group this chat was offered so far (brain.steadyGroups).
    fn steady(&self) -> Vec<String> {
        Vec::new()
    }
    /// keepSteady: the groups offered at this step join the chat's list.
    fn keep_steady(&mut self, _loaded: &[String]) {}
    /// Notes are waiting for this job.
    fn notes_waiting(&self) -> bool {
        false
    }
    /// Jobs, Remember a "no": the reason typed on a card's Deny in the last minute, taken once (brain.denyNote).
    fn deny_note(&mut self) -> String {
        String::new()
    }
    /// The answer is out (job-helps.js afterAnswer's job clock).
    /// Returns the job receipt's lines when there is one (afterAnswer's reply.receipt).
    fn answered(&mut self) -> Option<Value> {
        None
    }
    fn stop_after(&self) -> bool {
        false
    }
    /// The job carries on after a pause or a restart (handoff.js): the note the brain is told (job.carryOn).
    fn carry_on(&self) -> Option<String> {
        None
    }
    /// The steps that finished before the job carried on (job.before).
    fn before(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Try again or Edit (redo.js): the message is in the chat already, so the brain gets this hidden note instead of
    /// the message a second time.
    fn redo_note(&self) -> Option<String> {
        None
    }
    /// The job runs again on the message with this id, which is in the chat already.
    fn asked_before(&mut self, _id: &str) {}
    /// The session this job just switched to, when it runs again after pick_session (job.switchedTo).
    fn switched_to(&self) -> Option<String> {
        None
    }
    /// The specialist this chat was given (chat_hats.rs): every message in it goes straight there.
    fn chat_hat(&self) -> Option<prompt::Hat> {
        None
    }
    /// Decisions the model made on its own, from one reply (decisions.rs), with the confidence it gave.
    fn decided(&mut self, _confidence: Option<u32>, _list: Vec<super::decisions::Decision>) {}
    /// The session pick_session asked for this turn, and why (ctx.switchTo): the rest of the round waits and the turn
    /// ends, to run again in the new session.
    fn switch_to(&self) -> Option<(String, String)> {
        None
    }
    /// The job is to run on the rented model (rental_run.rs) but its Hire it card hasn't been pressed: the turn puts
    /// the message in the chat, shows the card (`rent_card`) and ends.
    fn rent_waits(&mut self) -> bool {
        false
    }
    fn rent_card(&mut self) {}
    /// The job runs again after its Hire it card was answered, with `carry_on` as its note (job.rentAgain).
    fn run_again(&self) -> bool {
        false
    }
    /// The chat memory of the rented model the replies come from now, when they do.
    fn rent_ctx(&self) -> Option<u64> {
        None
    }
    /// Whether earlier messages keep their turn notes for `model`: an engine on this computer then reads only what is new.
    fn keeps_notes(&self, _model: &str) -> bool {
        false
    }
    /// What rides in the turn note after its fixed part (`recalled`), without the entries an earlier note in view still
    /// `shown`, and the entries it shows, as [key, name].
    fn recalled_now(&mut self, recalled: &str, _shown: &std::collections::HashSet<String>) -> (String, Vec<Value>) {
        (recalled.to_string(), Vec::new())
    }
    /// A chat of `tokens` that hardly fits `memory` here: the Hire it card is offered while the job carries on.
    fn rent_big(&mut self, _tokens: usize, _memory: usize) {}
    /// The chat memory a request to `model` sends as max_tokens (llamacpp.js post: engine.currentCtx when the engine
    /// holds that brain). `asked` is the memory this step loads it with, if any: a brain already held keeps the memory
    /// it was loaded with when the step asks for none. A driver with no engine of its own sends what was asked.
    fn loaded_ctx(&self, _model: &str, asked: Option<u64>) -> Option<u64> {
        asked
    }
    /// Whether the engine holds `model` now, at any chat memory size. With One brain on, a brain already held is used
    /// as it is (see `one_brain_ctx`). A driver with no engine of its own holds nothing.
    fn holds(&self, _model: &str) -> bool {
        false
    }
    /// About how many seconds loading `model` takes (llamacpp.js estimateLoad), when the engine can say.
    fn load_secs(&self, _model: &str) -> Option<u64> {
        None
    }
    /// The tool groups this chat used in its last few messages (brain.stickyGroups).
    fn sticky(&self) -> Vec<String> {
        Vec::new()
    }
    /// A run of the loop is over: the groups it used stay for the chat's next messages (brain-prompting.js keepGroups).
    fn keep_groups(&mut self, _used: &[String], _turns: u32) {}
    /// Facts first's quiet step: the reply's words are not shown (its tokens go nowhere).
    fn quiet(&mut self, _on: bool) {}
    /// A run of the loop starts (runOn's own ctx: its free-page search count starts over).
    fn new_run(&mut self) {}
    /// The turn left the chat's first `from` messages out to fit the chat memory: the save moves them to the older
    /// file, so the next turn starts where this one's requests did.
    fn trimmed(&mut self, _from: usize) {}
}

/// toolbox.js STICKY_TURNS: a group used in a turn stays for this many more runs of the loop in that chat.
pub const STICKY_TURNS: u32 = 3;

/// brain.stickyGroups for one chat: each group a turn used, and how many more runs it stays for (in the order added).
#[derive(Debug, Clone, Default)]
pub struct Sticky(pub Vec<(String, u32)>);

impl Sticky {
    /// The groups still kept.
    pub fn groups(&self) -> Vec<String> {
        self.0.iter().filter(|g| g.1 > 0).map(|g| g.0.clone()).collect()
    }
    /// brain-prompting.js keepGroups: the rest count down, then the groups used now stay for STICKY_TURNS.
    pub fn keep(&mut self, used: &[String], turns: u32) {
        self.0.retain(|g| g.1 > 1);
        for g in self.0.iter_mut() {
            g.1 -= 1;
        }
        for u in used {
            match self.0.iter_mut().find(|g| &g.0 == u) {
                Some(g) => g.1 = turns,
                None => self.0.push((u.clone(), turns)),
            }
        }
    }
}

impl Driver for Script<'_> {
    fn reply(&mut self, _body: &Value, _review: bool) -> Built<Value> {
        Ok(Script::reply(self))
    }
    fn tool(&mut self, call: &Value, _msgs: &[Value]) -> Built<Ran> {
        self.result(call)
    }
}

/// Which part of a Max job a run of the loop is (solo-effort.js phase).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    None,
    Research,
    Plan,
    Do,
    Review,
    Fix,
    Answer,
}

/// solo-effort.js EFFORT_THINK (the owner, Dec 14 2026): how hard each step of each Effort level thinks, the same for one
/// model, its helper copies and hand-offs. Low: not at all. Medium: plans and reviews at low, does with thinking off.
/// High: plans and reviews at high, does at low. Max: plans at xhigh, everything else at high.
fn effort_think(effort: Effort, phase: Phase) -> Think {
    use Phase::*;
    match (effort, phase) {
        (Effort::Low, _) => Think::Off,
        (Effort::Medium, Research | Plan | Review | None) => Think::Low,
        (Effort::Medium, Do | Fix | Answer) => Think::Off,
        (Effort::High, Research | Plan | Review | None) => Think::High,
        (Effort::High, Do | Fix | Answer) => Think::Low,
        (Effort::Extreme, Plan | None) => Think::XHigh,
        (Effort::Extreme, _) => Think::High,
    }
}

/// One turn being worked out: the job's conversation and the requests sent so far.
pub struct Turn<'a> {
    env: &'a Env,
    text: String,
    effort: Effort,
    solo: bool,
    pub msgs: Vec<Value>,
    pub sent: Vec<Value>,
    driver: &'a mut dyn Driver,
    clock: &'a mut Clock,
    /// A run of the loop has happened in this job (Node's `ran`: later runs are "again").
    ran: bool,
    /// job.soloSeen and job.soloLedger: a High or Max job's repeat guard and record, through all its parts.
    solo_seen: HashMap<String, (usize, String)>,
    solo_actions: Vec<guards::Action>,
    /// Facts first (facts-first.js, job.factsState): set on the first run of a question of fact, carried by the later
    /// parts of a High or Max job with Effort on one brain.
    facts: Option<Facts>,
    /// The first message of the chat the requests send: the ones before it were left out to fit the chat memory.
    view_from: usize,
    /// Pictures attached to the message (their shelf entries) and the lines they add to it (ctx.pics, ctx.picNote).
    pics: Vec<Value>,
    pic_note: String,
    /// The message asks to change a picture attached now or one from a moment ago (ctx.wantsEdit).
    wants_edit: bool,
    /// The coding copy's research, plan and do steps ran this turn (moot.js phasedWork, ctx.phased): it doesn't run them
    /// again for a later job of the same turn.
    phased: bool,
    /// ctx.phase: which part of a phased or fixing job the helper copies work in (None: their steps are guessed).
    hat_phase: Phase,
    /// The reviewer's checks of the research and the plan (ctx.mootRounds), for the second look's minutes.
    moot_gates: Vec<MootRound>,
    /// The user quarantined the assistant after the review flagged it (moot.js held): no fix rounds.
    held: bool,
    /// Quick answers on CPU: a message with a link goes to the main brain instead (brain-run-on.js, 1.5.69).
    link_main: Option<String>,
    /// The turn only shows the Hire it card and ends (rental_run.rs).
    rent_waits: bool,
}

/// Facts first's record for one job (ctx.facts): what he remembered, and whether he was sent back to search.
#[derive(Debug, Clone, Default)]
struct Facts {
    memory: String,
    nudged: bool,
}

/// What Bob says when Facts first starts (brain-run-on.js).
const FACTS_ANNOUNCE: &str = "Facts first: I note what I remember, then check it against sources before I answer.";
/// brain-tool-runs.js runTool: part 1 of a page the app already opened this turn isn't fetched again.
/// web.js WEB_OFF, as Lightsmith words it (house.rs): what the research helper says with Web search off.
const WEB_OFF: &str = "Web search is off, so I can't look things up online. To let me, turn on Web search in Settings, Tools, then ask again.";

/// JS `text.replace(/\s+/g, ' ')`.
fn one_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !gap {
                out.push(' ');
            }
            gap = true;
        } else {
            out.push(c);
            gap = false;
        }
    }
    out
}

const ALREADY_OPEN: &str = "That page is already open above, from the start of this turn: use that text. For more of it, ask for part 2 or give find.";
/// brain-run-on.js #48: the same page and part again in one turn.
const PAGE_AGAIN: &str = "(Not read again: you already read that exact page and part this turn, and it gives the same text. To see more, call fetch_page with the same url and the next part number, or use find with a word you are looking for. If you have enough, answer now.)";

/// What the loop does after a check: one more step, or the turn's answer is in.
enum Next {
    Again,
    Done,
}

/// brain-hats.js runHat's force for a capped hat run: at most this many steps, and old tool results cut down on a
/// long memory (a repository job).
#[derive(Debug, Clone, Copy, Default)]
struct HatLimit {
    max_steps: Option<usize>,
    compact: bool,
}

/// One run of the loop's own record (brain-run-on.js ctx): the groups added, the checks done, the repeat guard and the
/// progress guards, what ran.
struct Ctx {
    /// What the last specialist hat did, for the chat to build on (brain-hats.js ctx.hatNotes).
    hat_notes: String,
    groups: Option<Groups>,
    no_tools: bool,
    last_round: bool,
    /// "Stop after this step" took effect (ctx.softStopped).
    soft_stopped: bool,
    /// The groups this run's calls belong to (runOn's `used`): they stay for the chat's next messages.
    used: Vec<String>,
    retrying: bool,
    /// Bob PR 489: times a call written as XML that never ran was asked again (twice at most).
    leak_retries: u8,
    /// Replies sent back for a confidence under decisions.rs DECIDE_MIN.
    low_confidence: u32,
    wrapped: bool,
    claim_checked: bool,
    /// A Hand did something this run (brain-run-on.js handsDid): a claim of a PC action is then not checked.
    hands_did: bool,
    observe_checked: bool,
    cant_retried: bool,
    /// An answer that said it didn't know was sent back with what the app found (`Driver::look_again`), and the next
    /// answer takes its place whether or not he called a tool.
    looked_again: bool,
    take_new: bool,
    said_checked: bool,
    record_checked: bool,
    promise_checked: bool,
    promise_undone_said: bool,
    hand_off_said: bool,
    fix_offered: bool,
    /// markCant: the "I can't" answer (its place in the chat) and how many tool results there were then.
    cant_at: Option<(usize, usize)>,
    /// callsSeen: each call's key, how often it came and its result.
    calls_seen: HashMap<String, (usize, String)>,
    repeat_skips: usize,
    /// Rounds in a row whose browser steps ran but found nothing new, still counted as progress (a form filled in again
    /// after the site failed). At most BROWSER_AGAIN, so a model clicking in circles is still stopped by "nothing new".
    browser_again: usize,
    repeat_stop: bool,
    progress: guards::Progress,
    last_doing: Option<(String, String)>,
    done_this_turn: Vec<String>,
    alt_tried: bool,
    bounced: HashMap<String, usize>,
    trail: guards::TrailSay,
    /// The ledger: what was asked for, each run, the end-of-turn nudges and whether a note was given.
    expect: Option<guards::Expect>,
    steps_asked: Vec<String>,
    actions: Vec<guards::Action>,
    seen: Vec<String>,
    nudged: usize,
    noted: bool,
    /// web.js: Web search is on and fetch_page usable, in a first run (brain-run-on.js webLinks).
    web_links: bool,
    /// A link was opened by the app this run (ctx.linkOpened), and the links it opened (ctx.openedUrls, by linkKey).
    link_opened: bool,
    opened_urls: Vec<String>,
    /// #48: the fetch_page calls that ran this run (ctx.pagesRead, by the repeat guard's key).
    pages_read: Vec<String>,
    /// job-helps.js ctx.web: the searches and pages read this run, for the sources and the confidence line.
    web: super::job_helps::WebRecord,
    /// job-helps.js ctx.codeEdits and ctx.testedAfterEdit (None until a code edit), and ctx.testsNudged.
    code_edits: Vec<String>,
    tested_after_edit: Option<bool>,
    tests_nudged: bool,
    /// ctx.noes: the "no"s said in this round, for the chat after its results.
    noes: Vec<String>,
    /// ctx.noteRedo: a note that came with the answer was read once.
    note_redo: bool,
    /// Facts first applies to this run (ctx.facts), and its quiet first step is next (ctx.quiet).
    facts: bool,
    /// Read what you were given (facts-first.js readFirstAsk): Some((named, vague)) when the ask hands Bob files to
    /// read; and whether its question-card bounce and its nudge were spent (ctx.readFirstBounced, readFirstNudged).
    read_first: Option<(bool, bool)>,
    read_first_bounced: bool,
    read_first_nudged: bool,
    /// Calls held by the plan safety net this run (ctx.planHolds).
    plan_holds: usize,
    quiet: bool,
}

impl Ctx {
    fn new(text: &str, no_tools: bool, pics: bool) -> Ctx {
        Ctx {
            groups: None,
            no_tools,
            last_round: false,
            soft_stopped: false,
            used: Vec::new(),
            retrying: false,
            leak_retries: 0,
            low_confidence: 0,
            hat_notes: String::new(),
            wrapped: false,
            claim_checked: false,
            hands_did: false,
            observe_checked: false,
            cant_retried: false,
            looked_again: false,
            take_new: false,
            said_checked: false,
            record_checked: false,
            promise_checked: false,
            promise_undone_said: false,
            hand_off_said: false,
            fix_offered: false,
            cant_at: None,
            calls_seen: HashMap::new(),
            repeat_skips: 0,
            browser_again: 0,
            repeat_stop: false,
            progress: guards::Progress::default(),
            last_doing: None,
            done_this_turn: Vec::new(),
            alt_tried: false,
            bounced: HashMap::new(),
            trail: guards::TrailSay::default(),
            expect: guards::expect_from(text, pics),
            steps_asked: Vec::new(),
            actions: Vec::new(),
            seen: Vec::new(),
            nudged: 0,
            noted: false,
            web_links: false,
            link_opened: false,
            opened_urls: Vec::new(),
            pages_read: Vec::new(),
            web: Default::default(),
            code_edits: Vec::new(),
            tested_after_edit: None,
            tests_nudged: false,
            noes: Vec::new(),
            note_redo: false,
            facts: false,
            read_first: None,
            read_first_bounced: false,
            read_first_nudged: false,
            plan_holds: 0,
            quiet: false,
        }
    }
}

/// tool-kinds.js volatile looks: their answer changes between calls, so they are never repeats (brain-words.js isLook).
const VOLATILE: &[&str] = &["app_look", "list_schedules", "make_password", "read_email", "tool_record", "read_calendar"];
/// Looks that always run again (a page still loading reads differently a moment later), yet still count as a Hand's
/// step, so a failed one asks for another way as Bob's does (Models issue 186; Bob keeps browser_read out of the
/// volatile looks, so two reads in a row were refused).
const LOOK_AGAIN: &[&str] = &["browser_read"];
/// Rounds whose browser steps ran but found nothing new, counted as progress at most this many times in a row (see
/// Ctx::browser_again; Models issue 186).
const BROWSER_AGAIN: usize = 5;
/// brain-words.js DOING_TOOLS. A Hand's tools count as doing too (brain-run-on.js: HAND_TOOLS or DOING_TOOLS).
const DOING_TOOLS: &[&str] = &["write_file", "edit_file", "save_spreadsheet"];
/// loop-help.js LOOK_TOGETHER: read-only looks that don't wait on anyone and aren't volatile.
const TOGETHER: &[&str] = &["list_folder", "read_file", "git_look", "code_map", "search_files", "find_in_documents", "bob_help", "show_made", "web_search", "fetch_page"];

/// A call's key for the repeat guard: loop-help.js nearKey for searches, brain-words.js callKey otherwise.
fn key_of(call: &Value) -> String {
    let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
    let args = call.pointer("/function/arguments").cloned().unwrap_or(Value::Null);
    guards::near_key(name, &args).unwrap_or_else(|| guards::call_key(name, &args))
}

/// brain.js repeatCheck: "new" the first time, "repeat" the second, "stop" from the third.
fn repeat_check(seen: &mut HashMap<String, (usize, String)>, key: &str) -> &'static str {
    match seen.get_mut(key) {
        None => {
            seen.insert(key.to_string(), (1, String::new()));
            "new"
        }
        Some(e) => {
            e.0 += 1;
            if e.0 >= 3 {
                "stop"
            } else {
                "repeat"
            }
        }
    }
}

/// tool-kinds.js toolMessage: the result names its call; ok only when it is known.
fn tool_message(call: &Value, text: &str, ok: Option<bool>) -> Value {
    let mut m = json!({ "role": "tool", "tool_name": call.pointer("/function/name").cloned().unwrap_or(Value::Null), "content": text });
    if let Some(id) = call.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        m["tool_call_id"] = json!(id);
    }
    if let Some(o) = ok {
        m["ok"] = json!(o);
    }
    m
}

/// job-helps.js SOFT_STOP_LINE.
const SOFT_STOP_LINE: &str = "⏸ Stopping after this step, as asked. Wrapping up with what I have.";

/// job-helps.js stepsRan: the tools that really ran since the ask, each with how often.
fn steps_ran(msgs: &[Value]) -> Vec<String> {
    let mut n: Vec<(String, usize)> = Vec::new();
    for m in msgs {
        if m["role"] != "tool" || jsre::test(r"^\(Not (?:run|done)", "", m.get("content").and_then(Value::as_str).unwrap_or("")) {
            continue;
        }
        let k = [m.get("tool_name"), m.get("name")].into_iter().flatten().find(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "a tool".into());
        match n.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 += 1,
            None => n.push((k, 1)),
        }
    }
    n.into_iter().take(12).map(|(k, c)| if c > 1 { format!("{k} ×{c}") } else { k }).collect()
}

/// brain-prompting.js mendCalls: a call cut off at the length limit never runs; the rest are mended where that's sure
/// (loop-help.js fixCalls), unless the "mend" helper is off, when they run as written.
fn mend(cfg: &Value, calls: &mut [Value], schema: &dyn Fn(&str) -> Option<Value>, bounced: &mut HashMap<String, usize>) -> Built<()> {
    if !loop_help::off(cfg, "mend") {
        return guards::fix_calls(calls, schema, &tools::all_names(), bounced).map_err(super::Unsupported);
    }
    for c in calls.iter_mut() {
        if c.as_object_mut().and_then(|o| o.remove("cut")).is_some() {
            let name = c.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
            c["bounce"] = json!(guards::cut_call(&name));
        } else if c.get("bounce").is_none() {
            if let Some(f) = c.get_mut("function").and_then(Value::as_object_mut) {
                f.remove("raw");
            }
        }
    }
    Ok(())
}

/// tool-kinds.js NOT_OFFERED: the line a call to a tool this job can't be offered gets back instead of running.
pub fn not_offered(name: &str) -> String {
    format!("(Not run: {name} isn't offered here. Use one of the tools you were given.)")
}

/// brain-run-on.js: the chat's line when a long coder's one more go thinks it through.
const RETRY_THINKS_LINE: &str = "Trying again, thinking it through this time.";

/// brain-run-on.js LONG_CODER: /qwen3\.6[-_ ]?35b/i, whose retries think it through.
fn long_coder(model: &str) -> bool {
    jsre::test(r"qwen3\.6[-_ ]?35b", "i", model)
}

/// One turn of a chat: the history before it, the user's words and the Effort. Returns the requests, in order, and
/// the conversation after the turn.
pub fn replay(env: &Env, history: Vec<Value>, text: &str, effort: &str, driver: &mut dyn Driver, clock: &mut Clock) -> Built<(Vec<Value>, Vec<Value>)> {
    let (mut msgs, mut sent) = (history, Vec::new());
    turn(env, &mut msgs, &mut sent, text, effort, driver, clock)?;
    Ok((sent, msgs))
}

/// Said when Borrow a brain would send the reply to another computer but this way of running has none to ask.
pub(crate) const BORROW_HERE: &str = "Borrow a brain: no other computer can be asked from here, so this reply is worked out here.";

/// One turn on `msgs` (the chat before it; the turn's messages are added to it as they come, so a turn that stops or
/// fails part way still leaves what it did, as Node's job copy does). The requests sent go in `sent`, also when the
/// turn stops or fails part way.
pub fn turn(env: &Env, msgs: &mut Vec<Value>, sent: &mut Vec<Value>, text: &str, effort: &str, driver: &mut dyn Driver, clock: &mut Clock) -> Built<()> {
    check_settings(&env.cfg)?;
    check_env(env)?;
    // Borrow a brain (brain-run-on.js): the reply goes to another of your devices, and is thought here when none
    // answers (live.rs borrowed). A driver with no devices to ask says so.
    let borrow_note = super::wants_borrow(&env.cfg, Effort::parse(effort), !driver.pics().is_empty());
    if borrow_note && !driver.borrow() {
        driver.event(json!({ "type": "announce", "text": BORROW_HERE }));
    }
    let solo = is_true(&env.cfg, "/soloEffort");
    let mut t = Turn { env, text: text.to_string(), effort: Effort::parse(effort), solo, msgs: std::mem::take(msgs), sent: Vec::new(), driver, clock, ran: false, solo_seen: HashMap::new(), solo_actions: Vec::new(), facts: None, view_from: 0, pics: Vec::new(), pic_note: String::new(), wants_edit: false, phased: false, moot_gates: Vec::new(), held: false, link_main: None, rent_waits: false, hat_phase: Phase::None };
    let base = t.msgs.len();
    // brain-run-on.js: a message for the rented model waits for its Hire it card, and nothing else runs.
    if t.driver.rent_waits() {
        t.rent_waits = true;
        let done = t.run_on("", Phase::None, false, None).map(|_| ());
        *msgs = std::mem::take(&mut t.msgs);
        *sent = std::mem::take(&mut t.sent);
        return done;
    }
    // brain-turns.js run: the moot's opening line, or Effort on one brain's,
    // before the ask goes into the chat.
    // A chat head answers in one run: no reviewer, no plan pass (docs/no-hobbles.md).
    if crate::chat_heads::of_turn(&env.cfg).is_some() {
        let done = t.run_on("", Phase::None, false, None).map(|_| ());
        *msgs = std::mem::take(&mut t.msgs);
        *sent = std::mem::take(&mut t.sent);
        return done;
    }
    if !solo && t.effort.careful() {
        let line = moot_opening(env, t.effort, base)?;
        t.driver.event(json!({ "type": "announce", "text": line }));
    }
    if solo && t.effort.careful() {
        t.driver.event(json!({ "type": "announce", "text": solo_opening(t.effort == Effort::Extreme) }));
    }
    let done = match (solo, t.effort) {
        (true, Effort::High) => t.solo_high(),
        (true, Effort::Extreme) => t.solo_max(),
        _ => t.run_on("", Phase::None, false, None).and_then(|_| if t.driver.stopped() || solo {
            Ok(())
        } else if t.effort.careful() {
            t.moot(base, false)
        } else if is_true(&env.cfg, "/netReview") {
            // brain-turns.js #30: Low and Medium with "Review by my other Bobs": a quick second look by a paired
            // machine when one is free; none free (or none paired): no check and no swap here.
            t.moot(base, true)
        } else {
            Ok(())
        }),
    };
    *msgs = std::mem::take(&mut t.msgs);
    *sent = std::mem::take(&mut t.sent);
    done
}

/// The brain slots a turn can run with (Settings, Models).
pub const JOB_SLOTS: &[&str] = &["bob", "tinker", "ledger", "scout", "painter", "reviewer", "housekeeping"];

/// moot.js reviewBrain: the brain that checks. The Review slot, else the main brain (which then checks its own work);
/// with One brain or Effort on one brain, always the main brain. (Deep thinking, a session brain, is refused by
/// check_settings.)
pub fn review_model(cfg: &Value) -> Option<String> {
    let main = cfg.pointer("/models/bob").and_then(Value::as_str).filter(|s| !s.is_empty());
    let own = cfg.pointer("/models/reviewer").and_then(Value::as_str).filter(|s| !s.is_empty());
    if js::truthy(cfg.get("oneBrain")) || is_true(cfg, "/soloEffort") {
        return main.map(str::to_string);
    }
    own.or(main).map(str::to_string)
}

/// brain-asking.js fitCtx, the part that reads the brain file: a size asked for is never more than the brain was made
/// for (`Env::max_ctx`, its file's context length, when known). No size asked stays none. Long memory (a stretched
/// size) and the built-in graphics room check are the engine launcher's (engine/args.rs), as in Lightsmith the
/// launcher picks the size it loads with.
pub fn fit_ctx(env: &Env, want: Option<u64>) -> Option<u64> {
    want.map(|w| env.max_ctx.filter(|m| *m > 0).map_or(w, |m| m.min(w)))
}

/// step-thinking.js stepThinkingOn: "Think to plan and review, not on each step", on unless switched off.
pub fn step_thinking_on(cfg: &Value) -> bool {
    cfg.get("stepThinking") != Some(&Value::Bool(false))
}

/// What about the computer and the brain a turn can't be built for. Nothing, now: a brain file that says its own
/// length is fitted (fit_ctx); every brain slot runs (the job slots as the turn's brains, the others only through the
/// tools that use them: painter, video, music, sound, voice, memory search); thinking on every step is
/// `step_thinking_on`.
fn check_env(_env: &Env) -> Built<()> {
    Ok(())
}

fn hidden(content: &str) -> Value {
    json!({ "role": "system", "content": content, "hidden": true })
}

fn calls_of(m: &Value) -> Option<&Vec<Value>> {
    m.get("tool_calls").and_then(Value::as_array).filter(|a| !a.is_empty())
}

impl Turn<'_> {
    fn model(&self) -> Built<String> {
        // brain-run-on.js: Low effort chats on the session's brain (sessions.js modelFor: Quick answers on CPU, Art,
        // Coding, Office, Gaming); Medium and up draft on the big brain (moot.js draftBrain: Deep thinking if one is
        // picked, else the main brain).
        let cfg = &self.env.cfg;
        if let Some(m) = self.link_main.as_ref().filter(|_| self.effort == Effort::Low) {
            return Ok(m.clone());
        }
        let picked = if self.effort == Effort::Low {
            crate::status::model_for(cfg, "bob").0
        } else if !is_true(cfg, "/oneBrain") && !is_true(cfg, "/soloEffort") {
            cfg.pointer("/sessionBrains/deep").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_default()
        } else {
            String::new()
        };
        if !picked.is_empty() {
            return Ok(picked);
        }
        match self.env.cfg.pointer("/models/bob").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(m) => Ok(m.to_string()),
            None => super::stop_plainly("No brain is picked for chat yet. Pick one in Settings, Brains, then send the message again."),
        }
    }

    /// Older lookup replies shrink to a line each (`lightwell_browse::shrink`). The model can make the same call again, so
    /// the repeat guard forgets it.
    fn shrink_lookups(&mut self, ctx: &mut Ctx) {
        for call in crate::lightwell_browse::shrink(&mut self.msgs[self.view_from..]) {
            for key in [key_of(&call), guards::call_key("lookup", call.pointer("/function/arguments").unwrap_or(&Value::Null))] {
                ctx.calls_seen.remove(&key);
                ctx.progress.forget(&key);
            }
        }
    }

    /// Old notes go together, when they fill a quarter of the chat memory or the request is over it: the engine then
    /// reads the chat again once, and the entries they showed are shown again.
    fn drop_old_notes(&mut self) {
        let now = self.msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
        for m in self.msgs[..now].iter_mut().filter_map(Value::as_object_mut) {
            m.remove(NOTE);
            m.remove(NOTE_SHOWS);
        }
    }

    /// Keeps what a request sends within the chat memory (`memory` tokens), leaving room for the reply. `fixed` is
    /// what every request carries besides the chat (system prompt, turn note, tool list). Over the limit, the oldest
    /// exchanges before this turn are left out in one chunk, back to two thirds of the room the limit leaves for the
    /// chat (chats::cut_point), so the
    /// start of the prompt stays the same for many steps and turns and the engine's prompt cache holds. A turn too big
    /// on its own sets its oldest tool results aside, oldest first. If even the turn's own words don't fit, the turn
    /// stops and says how to go on.
    fn fit_memory(&mut self, turn_start: usize, memory: usize, fixed: usize) -> Built<()> {
        let reply_room = (memory / 4).min(16384);
        let limit = memory.saturating_sub(reply_room);
        let size = |msgs: &[Value]| fixed + chats::tokens(msgs);
        if size(&self.msgs[self.view_from..]) <= limit {
            return Ok(());
        }
        self.drop_old_notes();
        if size(&self.msgs[self.view_from..]) <= limit {
            return Ok(());
        }
        // Room for the chat is what the limit leaves after the fixed part; a trim cuts the chat back to two thirds of
        // that room. (Two thirds of the whole limit, less the fixed part, left no room at all once the system prompt
        // and tools took a third of a small memory: every turn then dropped the whole history. Found on the desktop, Dec 7.)
        let low = limit.saturating_sub(fixed) * 2 / 3;
        let turn_start = turn_start.max(self.view_from);
        // The earliest exchange from which the chat, this turn included, fits `low`; else this turn's own ask.
        let from = chats::cut_point(&self.msgs, self.view_from, usize::MAX, low).min(turn_start);
        if from > self.view_from {
            self.view_from = from;
            self.driver.trimmed(from);
        }
        // The turn on its own is still too big: its oldest tool results go, keeping the latest round.
        if size(&self.msgs[self.view_from..]) > limit {
            let last_tool = self.msgs.iter().rposition(|m| m["role"] == "assistant" && calls_of(m).is_some()).unwrap_or(self.msgs.len());
            for i in turn_start..last_tool {
                if size(&self.msgs[self.view_from..]) <= limit * 2 / 3 {
                    break;
                }
                if self.msgs[i]["role"] == "tool" && self.msgs[i]["content"].as_str() != Some(SET_ASIDE) {
                    self.msgs[i]["content"] = json!(SET_ASIDE);
                }
            }
        }
        if size(&self.msgs[self.view_from..]) > limit {
            return stop_plainly(format!("This request needs more chat memory than the Size setting gives ({memory} tokens). Raise Size in Settings, or ask for less at once."));
        }
        Ok(())
    }

    /// brain-turns.js look: each attached picture's line for the message. The eyes brain (models.eyes), when set,
    /// describes a picture it hasn't seen yet, once (kept on the shelf); a picture with no description goes to the
    /// chat brain itself (the returned base64 pictures).
    fn look(&mut self, pics: &[Value]) -> Built<(String, Vec<String>)> {
        let eyes = self.env.cfg.pointer("/models/eyes").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)));
        let mut notes = Vec::new();
        let mut direct = Vec::new();
        for r in pics {
            let mut seen = js::string_or_empty(r.get("seen"));
            if seen.is_empty() {
                if let Some(eyes) = &eyes {
                    let pic = self.driver.pic_base64(r).unwrap_or_default();
                    let messages = [json!({ "role": "user", "content": pictures::EYES_ASK, "images": [pic] })];
                    self.driver.quiet(true);
                    self.driver.looking(Some(&js::string(r.get("name"))));
                    let reply = self.send(&Ask { model: eyes, messages: &messages, tools: &[], loaded_ctx: None, think: Think::Own, lc: self.env.cfg.get("llamacpp"), presets: self.env.cfg.get("qwenPresets"), coding: false, one_slot: request::one_slot(&self.env.cfg) }, false);
                    self.driver.quiet(false);
                    self.driver.looking(None);
                    seen = js::trim(reply?["content"].as_str().unwrap_or("")).to_string();
                    if !seen.is_empty() {
                        self.driver.seen(&js::string(r.get("id")), &seen);
                    }
                }
            }
            if seen.is_empty() {
                if let Some(b) = self.driver.pic_base64(r) {
                    direct.push(b);
                }
            }
            notes.push(pictures::pic_note(r, &seen));
        }
        Ok((notes.join("\n"), direct))
    }

    /// Sends one request and returns the answer.
    fn send(&mut self, ask: &Ask, review: bool) -> Built<Value> {
        let b = request::body(ask)?;
        self.sent.push(b.clone());
        self.clock.sent += 1;
        self.driver.reply(&b, review)
    }

    /// brain-run-on.js runOn: one run of the job loop. `note` is Bob's hidden note for this part of a High or Max job
    /// (job.soloStep), `left` what is left of a Max job's budget (job.soloLeft). Returns nothing; the replies and tool
    /// results are in self.msgs.
    fn run_on(&mut self, note: &str, phase: Phase, no_tools: bool, left: Option<usize>) -> Built<bool> {
        let last_is_ask = self.msgs.iter().rev().find(|m| m["role"] == "user").is_some_and(|u| hats_text(u).starts_with(&self.text));
        // 1.5.41: run again after a session switch, or on Try again and Edit: the user's message is in the chat once
        // already, so the brain gets only the hidden note (auto_session.rs switched_note, live.rs REDO_NOTE).
        let rerun = if self.ran || !last_is_ask { None } else { self.driver.switched_to().map(|id| super::auto_session::switched_note(&id)).or_else(|| self.driver.redo_note()) };
        // brain-run-on.js: a later part of a job runs "again" (a hidden note only) while the chat's last message is
        // still its ask. When another message came after it, the part starts as a first run does: the ask goes into
        // the chat again, with its notes.
        // The same after a Hire it card was answered: the hidden note says what was pressed.
        let pressed = if self.ran || !last_is_ask || !self.driver.run_again() { None } else { self.driver.carry_on() };
        let again = (self.ran || rerun.is_some() || pressed.is_some()) && last_is_ask;
        self.ran = true;
        self.driver.new_run();
        if let Some(n) = rerun {
            if let Some(id) = self.msgs.iter().rfind(|m| m["role"] == "user").and_then(|u| u["id"].as_str().map(str::to_string)) {
                self.driver.asked_before(&id);
            }
            self.msgs.push(hidden(&if note.is_empty() { n } else { format!("{n}\n\n{note}") }));
        } else if let Some(n) = pressed {
            self.msgs.push(hidden(&if note.is_empty() { n } else { format!("{n}\n\n{note}") }));
        } else if again {
            self.msgs.push(hidden(note));
        } else {
            prompt::settle_old(&mut self.msgs);
            let mut user = json!({ "role": "user", "content": self.text });
            // 1.5.94: a picture edit in plain English ("make her hair red"): the picture attached now, or else the
            // newest one in this chat (attached or made a moment ago).
            let pics = self.driver.pics();
            let recent = if pics.is_empty() {
                let inn = self.env.home.inn_dir.clone();
                let env = self.env;
                pictures::recent_picture(&self.msgs, &|id| crate::refs::find(&inn, id).map(|r| js::string(r.get("name"))), &|n| pictures::find_painted(env, n))
            } else {
                None
            };
            self.wants_edit = pictures::wants_picture_edit(&self.text, !pics.is_empty(), recent.is_some());
            if !pics.is_empty() {
                let (note, images) = self.look(&pics)?;
                user["content"] = json!(format!("{}\n\n{note}", self.text));
                user["refs"] = json!(pics.iter().map(|r| r.get("id").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>());
                user["text"] = json!(self.text);
                if !images.is_empty() {
                    user["images"] = json!(images);
                }
                self.pic_note = note;
            }
            self.pics = pics;
            self.driver.editing(self.wants_edit, if self.wants_edit && self.pics.is_empty() { recent.clone() } else { None });
            if self.wants_edit {
                let names: Vec<String> = if self.pics.is_empty() { recent.into_iter().collect() } else { self.pics.iter().map(|r| js::string(r.get("name"))).collect() };
                user["content"] = json!(format!("{}\n\n{}", js::string(user.get("content")), pictures::edit_hint(&names)));
                user["text"] = json!(self.text);
            }
            // 1.5.38: carrying on after a pause or a restart, the brain is told which steps already finished (the chat
            // shows only the user's own words).
            if let Some(note) = self.driver.carry_on() {
                user["content"] = json!(format!("{}\n\n{note}", js::string(user.get("content"))));
                user["text"] = json!(self.text);
            }
            self.driver.asked(&mut user);
            self.msgs.push(user);
            // Skills (Lightsmith's own, off by default): "/name" at the start of the message loads that skill for the
            // chat, as a hidden note after the message that stays in the saved chat.
            if let Some(note) = crate::skills::forced_note(&self.env.cfg, &self.env.home, &self.text) {
                self.msgs.push(hidden(&note));
            }
        }
        if self.rent_waits {
            self.driver.rent_card();
            return Ok(false);
        }
        // The hidden notes a first run adds before its first step (brain-run-on.js), when they apply.
        // Jobs, One question before a vague big job: a hint to ask once with ask_user before starting.
        if !again && super::job_helps::on(&self.env.cfg, "askFirst") && super::job_helps::big_ask(&self.text, self.effort.big()) {
            self.msgs.push(hidden(&super::job_helps::ask_first_note(&who(&self.env.cfg))));
        }
        // A long pasted text is answered from the message, not looked for on the computer (loop-help.js PASTED_NOTE).
        if !again && !no_tools && !loop_help::off(&self.env.cfg, "note") && pasted_text(&self.text) {
            let w = who(&self.env.cfg);
            self.msgs.push(hidden(&format!("{w} pasted the text into the message itself: answer from it. File names, settings and paths inside it are part of that text, not things to open, unless {w} asks you to open them.")));
        }
        // A later part of the job (again) carries no pictures (brain-turns.js passes them to the first run only).
        let mut ctx = Ctx::new(&self.text, no_tools, !again && !self.pics.is_empty());
        // Item 171: the last action that finished before Bob was closed (or the job paused), asked for again first
        // thing, hands back its result instead of running twice.
        if let Some((name, args, text)) = super::handoff::last_finished(&self.driver.before()) {
            ctx.last_doing = Some((guards::call_key(&name, &args), format!("{text} (this finished before Bob was closed)")));
        }
        if self.solo {
            // job.soloSeen: the repeat guard and the record go on through every part of a High or Max job.
            ctx.calls_seen = std::mem::take(&mut self.solo_seen);
            if again {
                ctx.actions = self.solo_actions.clone();
            }
        }
        // chat-hats.js: a chat with a specialist of its own goes straight to it, every message, with no front desk first.
        // A later part of a High or Max job brings its own note along.
        if let Some(hat) = self.driver.chat_hat() {
            self.hat_answers(&mut ctx, hat, note, phase)?;
            if self.solo {
                self.solo_seen = std::mem::take(&mut ctx.calls_seen);
                self.solo_actions = ctx.actions.clone();
            }
            return Ok(false);
        }
        // 1.5.69: with Quick answers on CPU, Low chat runs on the small Quick brain, which is poor at reading web pages. A
        // message with a link in it (or one about a link from earlier) goes to the main brain instead, in the Normal
        // session, with Web search on. A load costs time, so the line says how long when the main brain isn't held.
        if !again && self.effort == Effort::Low && self.link_main.is_none() && is_true(&self.env.cfg, "/quickOnCpu") && crate::status::current_session(&self.env.cfg)["id"] == "normal" && run_tools::web_on(&self.env.cfg) && !tools::off_tools(self.env)?.contains("fetch_page") {
            let turn_start = self.msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
            let quick = self.model()?;
            let mut cfg = self.env.cfg.clone();
            cfg["quickOnCpu"] = json!(false);
            let (main, _, _) = crate::status::model_for(&cfg, "bob");
            if facts::link_turn(&self.text, &self.msgs[..turn_start]) && !main.is_empty() && !crate::status::same_model(&main, &quick) {
                let held = self.driver.holds(&main);
                let how = if held { String::new() } else { match self.driver.load_secs(&main) { Some(s) => format!(" (loading it, about {s} seconds)"), None => " (loading it)".into() } };
                self.driver.event(json!({ "type": "announce", "text": format!("This one has a link in it, so the main brain takes it{how}.") }));
                self.link_main = Some(main);
            }
        }
        // 1.5.60 and 1.5.65: a link in the message (or, for "that page", the newest one in the last few messages), with
        // Web search on: the app opens it first, as a normal fetch_page step, before the brain answers.
        ctx.web_links = !again && run_tools::web_on(&self.env.cfg) && !tools::off_tools(self.env)?.contains("fetch_page");
        if ctx.web_links {
            let turn_start = self.msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
            let url = facts::find_links(&self.text, 1).into_iter().next().or_else(|| if facts::refers_to_link(&self.text) { facts::earlier_link(&self.msgs[..turn_start]) } else { None });
            if let Some(u) = url {
                self.open_link(&mut ctx, &u)?;
            }
        }
        if !again && !no_tools && phase != Phase::Plan && !loop_help::off(&self.env.cfg, "plan") {
            ctx.steps_asked = guards::asked_steps(&self.text);
            if !ctx.steps_asked.is_empty() {
                self.msgs.push(hidden(&guards::plan_line(&ctx.steps_asked)));
            }
        }
        let done = self.run_steps(&mut ctx, note, phase, again, left);
        if done.is_ok() {
            self.driver.keep_groups(&ctx.used, tools::tool_set(family_of(&self.model()?)).sticky.map_or(STICKY_TURNS, |s| s.min(STICKY_TURNS)));
        }
        if self.solo {
            self.solo_seen = std::mem::take(&mut ctx.calls_seen);
            self.solo_actions = ctx.actions.clone();
        }
        done.map(|_| ctx.repeat_stop)
    }

    /// The chat's own specialist answers this message (or this part of a job): what it wrote is the answer.
    fn hat_answers(&mut self, ctx: &mut Ctx, hat: prompt::Hat, note: &str, phase: Phase) -> Built<()> {
        let task = if note.is_empty() { self.text.clone() } else { format!("{}\n\n{note}", self.text) };
        ctx.groups = Some(Groups::start(self.env, &self.text, None, &[])?);
        let text = self.run_hat_in(phase, ctx, hat.id(), &task)?;
        let mut said = json!({ "role": "assistant", "content": text });
        self.driver.said(&mut said);
        self.msgs.push(said);
        let list = super::decisions::decisions_in(&text);
        if !list.is_empty() {
            self.driver.decided(super::decisions::confidence_in(&text), list);
        }
        let ri = Some(self.msgs.len() - 1);
        self.check_turn(ctx, &ri, false, false);
        self.after_answer(ctx, &ri);
        let notes = std::mem::take(&mut ctx.hat_notes);
        if !notes.is_empty() {
            self.msgs.push(hidden(&notes));
        }
        Ok(())
    }

    /// The steps of one run of the loop (brain-run-on.js runOn's `for (step ...)`), with the checks after each reply
    /// and each round of tool calls in Node's order.
    fn run_steps(&mut self, ctx: &mut Ctx, note: &str, phase: Phase, again: bool, left: Option<usize>) -> Built<()> {
        let env = self.env;
        let who = who(&env.cfg);
        let turn_start = self.msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
        if !again && !note.is_empty() {
            self.msgs.push(hidden(note));
        }
        // Facts first (facts-first.js): on a question of fact he first writes down what he remembers (one quiet step, no
        // tools, kept hidden), then must look it up before he answers. Off by default (factsFirst 'off'); only when a
        // web search can run. A later part of a High or Max job carries the first part's record.
        if again && self.facts.is_some() {
            ctx.facts = true;
        } else if !again && !ctx.no_tools && facts::facts_first_for(&env.cfg, self.effort, &self.text, run_tools::web_on(&env.cfg) && !tools::off_tools(env)?.contains("web_search")) {
            self.facts = Some(Facts::default());
            ctx.facts = true;
            ctx.quiet = true;
            self.msgs.push(hidden(&words::FACTS_RECALL_NOTE.replace("{{WHO}}", &who)));
            self.driver.event(json!({ "type": "announce", "text": FACTS_ANNOUNCE }));
        }
        // Read what you were given (off unless switched on): a file or folder named in the ask is read before Bob answers
        // or asks; "my documents" without a path means he looks in his readable folders before asking.
        if !again && !ctx.no_tools && super::is_true(&env.cfg, "/readFirst") && !tools::off_tools(env)?.contains("read_file") {
            ctx.read_first = facts::read_first_ask(&self.text);
        }
        // The brain: Low is the chat brain with thinking off; Medium and up draft on the big brain (moot.js draftBrain).
        let model = self.model()?;
        let family = family_of(&model);
        let asked_ctx = if self.effort == Effort::Low { session_low_ctx(&env.cfg, &model) } else { first_ctx(&env.cfg, &model, self.driver.holds(&model)) };
        // A retry that thinks it through keeps the brain's own thinking for the rest of the run (below).
        let mut own_think = false;
        let asked_ctx = one_brain_ctx(&env.cfg, self.driver.holds(&model)).unwrap_or(asked_ctx);
        // brain-asking.js: a size picked for this brain wins, for every step on it.
        let picked = picked_ctx(&env.cfg, &model);
        // brain-asking.js fitCtx: never more than the brain file says it holds, except a stretched size picked by hand
        // with Extended context on.
        let stretched = picked.filter(|v| crate::engine::extras::stretch_on(&env.cfg) && crate::place::STRETCH_CHOICES.contains(v));
        let asked_ctx = stretched.or_else(|| fit_ctx(env, picked.or(asked_ctx)));
        // Quick follow-ups in long chats (quick.rs): every group this chat was offered stays, after the sticky ones.
        let follow_ups = super::quick::follow_ups_on(&env.cfg);
        let mut kept = self.driver.sticky();
        if follow_ups {
            for g in self.driver.steady() {
                if !kept.contains(&g) {
                    kept.push(g);
                }
            }
        }
        ctx.groups = Some(Groups::start(env, &self.text, family, &kept)?.with_run_code(env).with_lab(env).with_find_files(env).with_heads(env));
        // The groups the message means (meaning.rs), on the turn's first run only, while tools are offered.
        if !again && !ctx.no_tools {
            let fresh = ctx.groups.as_mut().unwrap().add_meaning(&env.meaning_groups);
            if !fresh.is_empty() {
                crate::logbook::log(&env.cfg, "toolbox", &format!("added by meaning: {}", fresh.join(", ")));
            }
        }
        // 1.5.94: an edit needs make_image at hand (added only where this computer has the pictures group).
        if self.wants_edit {
            ctx.groups.as_mut().expect("groups are set").add("pictures");
        }
        let state = prompt::real_state(env, &model, crate::status::current_session(&env.cfg)["label"].as_str().unwrap_or("Normal"), 0);
        let turn_time = self.clock.text()?;
        // A public room's job (mesh_jobs.rs): its own short prompt and note, with its room's tools at hand.
        let public = crate::mesh_jobs::public_of(&env.cfg);
        for t in public.and_then(|g| g["tools"].as_array()).into_iter().flatten().filter_map(Value::as_str) {
            let g = ctx.groups.as_mut().expect("groups are set");
            if let Some(id) = g.group_of(t) {
                g.add(&id);
            }
        }
        let mut base_note = match public {
            Some(_) => crate::mesh_jobs::public_note(&turn_time),
            None => prompt::turn_note(env, &turn_time, &state, self.effort, self.solo),
        };
        // Skills (Lightsmith's own, off by default): the chat's own skill rides in the turn note, which sits just before
        // the latest message and changes every turn anyway, so the start of the prompt stays the same.
        let skill = crate::skills::job_note(&env.cfg, &env.home, "bob");
        if !skill.is_empty() {
            base_note = format!("{base_note}\n\n{skill}");
        }
        // brain.js: no step limit, except cfg.stepCap (tests only, never set by the app) and what a Max job has left.
        let cap = self.env.cfg.get("stepCap").and_then(Value::as_f64).filter(|c| *c > 0.0).map(|c| c as usize);
        let mut max_steps = match (cap, left) {
            (c, Some(l)) => Some(c.map_or(l, |c| c.min(l)).max(2)),
            (c, None) => c,
        };
        // loop-guard.js extraSteps: still finding new things at the last step gives two more steps, once a turn.
        let mut extra_given = false;
        let plan_step = self.solo && phase == Phase::Plan;
        let mut step: isize = 0;
        loop {
            if self.driver.stopped() {
                return unsupported("Stopped.");
            }
            // Jobs (job-helps.js): "Stop after this step" pressed (or a wrap word): no more tools, he wraps up.
            if !ctx.last_round && step > 0 && !ctx.soft_stopped && self.driver.stop_after() {
                ctx.soft_stopped = true;
                ctx.no_tools = true;
                ctx.last_round = true;
                let ran = steps_ran(&self.msgs[turn_start..]);
                let found = if ran.is_empty() { "No step ran yet, so there is nothing found to report.".to_string() } else { format!("The steps that really ran: {}. Report only what their results say; count nothing they didn't show.", ran.join(", ")) };
                self.msgs.push(hidden(&format!("{who} pressed \"Stop after this step\". Don't start anything new: no more tool calls. Say plainly what you did and found, what is left undone, and how to carry on. {found}")));
                self.driver.event(json!({ "type": "announce", "text": SOFT_STOP_LINE }));
            } else if !ctx.last_round && step > 0 && self.driver.time_check()? {
                ctx.no_tools = true;
                ctx.last_round = true;
                let mins = super::job_helps::time_minutes(&env.cfg);
                self.msgs.push(hidden(&format!("This job has used its time limit ({mins} minutes), and {who} didn't give more. No more tool calls: say plainly what you did and found, what is left, and how to carry on.")));
            } else if step == 0 {
                self.driver.time_check()?;
            }
            let tool_ran = self.msgs[turn_start..].iter().any(|m| m["role"] == "tool");
            if max_steps.is_some_and(|m| step + 1 >= m as isize) && tool_ran && !ctx.no_tools {
                let p = &ctx.progress;
                if !extra_given && p.stale == 0 && p.errors == 0 && !p.trail.is_empty() {
                    extra_given = true;
                    max_steps = max_steps.map(|m| m + 2);
                } else {
                    // brain-run-on.js: the last step: no more tools, so the answer is made from what was found.
                    ctx.no_tools = true;
                    ctx.last_round = true;
                    let m = max_steps.unwrap_or(0);
                    self.driver.event(json!({ "type": "announce", "text": format!("(I stopped using tools: this chat's {m}-step limit was reached. Here's what I have.)") }));
                }
            }
            // Quick follow-ups: the groups in one fixed order (toolbox.js inGroupOrder), whatever order they came in.
            if follow_ups {
                let g = ctx.groups.as_mut().expect("groups are set");
                let order = g.ids();
                g.loaded.sort_by_key(|id| order.iter().position(|o| o == id).unwrap_or(usize::MAX));
            }
            let groups = ctx.groups.clone().expect("groups are set");
            let mut tools = if ctx.no_tools || ctx.quiet { Vec::new() } else { groups.front_desk_tools(env)? };
            if plan_step {
                tools.retain(|t| tools::look_only(t["function"]["name"].as_str().unwrap_or("")));
            }
            if follow_ups {
                self.driver.keep_steady(&groups.loaded);
            }
            // The job reads the notes typed in its chat at the start of each step, and its chat says so (readNotes).
            let (notes, typed) = self.driver.take_notes();
            if !notes.is_empty() {
                self.msgs.push(hidden(&super::job_helps::note_for_big(&notes, &who, typed)));
                self.driver.event(json!({ "type": "announce", "text": super::job_helps::note_got_line(&notes) }));
            }
            // 1.5.66 and 1.5.206: Bob's own one more go, on a long coder brain (or with loopHelpOn "think", for the loop
            // test), thinks it through: from here on the turn uses the brain's own thinking (Node sets think to
            // undefined for the rest of the run). The same loaded brain does it, no reload.
            let retry_thinks = ctx.retrying && self.effort == Effort::Low && !own_think && (long_coder(&model) || super::loop_help::on(&env.cfg, "think"));
            if retry_thinks {
                own_think = true;
                if long_coder(&model) {
                    self.driver.event(json!({ "type": "announce", "text": RETRY_THINKS_LINE }));
                }
            }
            ctx.retrying = false;
            // stepThink: a retry that thinks it through keeps the brain's own thinking (Effort on one brain still decides).
            let doing = tool_ran && !ctx.no_tools;
            let think_now = if own_think && !self.solo && (retry_thinks || ctx.last_round || !doing || !step_thinking_on(&env.cfg)) { Think::Own } else { self.step_think(phase, doing, ctx.last_round) };
            let loaded_ctx = self.driver.loaded_ctx(&model, asked_ctx);
            // Worked out at every step, as Node does: it reads the memory file each time, so a fact remembered in this turn
            // is in the next step's system prompt (the prefix changes there, in Node too), and the groups added so far.
            let steady = match public {
                Some(g) => {
                    let here: Vec<&str> = tools.iter().filter_map(|t| t["function"]["name"].as_str()).collect();
                    crate::mesh_jobs::public_prompt(g, &here)
                }
                None => prompt::with_limits(env, prompt::system_prompt(env, None, words::NOW_IN_NOTE, None, &self.clock.today_if(super::recall::expiry_on(&env.cfg))?), Some(&groups), None)?,
            };
            // Bob stopped with "more than this brain can hold" once a chat outgrew the memory; Lightsmith leaves the
            // oldest exchanges out instead, in one chunk (fit_memory).
            // On a rented model the chat has that model's memory.
            let own = loaded_ctx.unwrap_or_else(|| chat_ctx(&env.cfg)) as usize;
            if step == 0 {
                self.driver.rent_big(chats::tokens(&self.msgs[self.view_from..]), own);
            }
            let memory = self.driver.rent_ctx().map_or(own, |c| c as usize);
            // Earlier messages keep the notes they were sent with (request.rs note_in_message says why).
            let keeps = !follow_ups && self.driver.keeps_notes(&model);
            let now = self.msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
            let old: usize = self.msgs[self.view_from.min(now)..now].iter().filter_map(|m| m[NOTE].as_str()).map(js_len).sum();
            if old / 3 > memory / 4 {
                self.drop_old_notes();
            }
            // This message's own note is counted with the message once it has been sent.
            let note_len = if self.msgs.get(now).is_some_and(|m| m[NOTE].is_string()) { 0 } else { js_len(&base_note) + js_len(&env.recalled) };
            let fixed = (js_len(&steady) + note_len + serde_json::to_string(&tools).map(|t| t.len()).unwrap_or(0)) / 3;
            self.shrink_lookups(ctx);
            self.fit_memory(turn_start, memory, fixed)?;
            let mut view: Vec<Value> = self.msgs[self.view_from..].to_vec();
            stale_hand_errors(&mut view, turn_start.saturating_sub(self.view_from));
            // loopView: the last-round note, else the "where we are" note ("note" helper); none at all with the loop
            // helpers off (plainLoop).
            let plain = loop_help::plain(&env.cfg);
            let track = if plain {
                String::new()
            } else if ctx.last_round {
                words::LAST_ROUND_NOTE.replace("{{WHO}}", &who)
            } else if loop_help::off(&env.cfg, "note") || crate::chat_heads::of_turn(&env.cfg).is_some() {
                String::new()
            } else {
                prompt::on_track_note(&self.text, &self.msgs[turn_start..], step.max(0) as usize, max_steps, &who)
            };
            if !track.is_empty() {
                view.push(json!({ "role": "system", "content": track }));
            }
            // With the loop helpers off (plainLoop) Bob puts the time in the system prompt itself, before the chat. That
            // changes the prefix every turn and breaks the server's cache (AGENTS.md: keep the prompt prefix stable), so
            // Lightsmith keeps the steady system prompt and the turn note near the end here too; only the helper notes
            // (on-track, last round, waiting switch) go. A deliberate difference from Bob (tests/prompts.rs deliberate).
            let messages = {
                let mut messages = vec![json!({ "role": "system", "content": steady })];
                // 1.5.207: one short line while a switch offered on a card waits for its press (said-done.js pendingLine).
                let mut note_text = base_note.clone();
                let pending = self.driver.pending();
                let names: Vec<String> = tools::switches_off(env).into_iter().filter(|s| pending.contains(&s.key)).map(|s| s.name).collect();
                if !plain && public.is_none() && !names.is_empty() {
                    note_text = format!("{note_text}\n{}: offered, not on yet (waiting for a press on the card).", names.join("; "));
                }
                let mut recalled = env.recalled.clone();
                if keeps {
                    let shown = self.msgs[self.view_from.min(now)..now].iter().filter_map(|m| m[NOTE_SHOWS].as_array()).flatten().filter_map(|s| s[0].as_str().map(str::to_string)).collect();
                    let shows;
                    (recalled, shows) = self.driver.recalled_now(&env.recalled, &shown);
                    if let Some(m) = self.msgs.get_mut(now).filter(|m| m["role"] == "user") {
                        m[NOTE_SHOWS] = Value::Array(shows);
                    }
                }
                if !recalled.is_empty() {
                    note_text = format!("{note_text}\n\n{recalled}");
                }
                if keeps {
                    if let Some(m) = self.msgs.get_mut(now).filter(|m| m["role"] == "user") {
                        m[NOTE] = json!(note_text);
                    }
                    view = with_old_notes(view);
                }
                // Quick follow-ups: the note goes just after the latest message (brain-words.js noteAfterAsk).
                messages.extend(if follow_ups { super::quick::note_after_ask(view, &note_text) } else { meanwhile_near(view, &note_text) });
                messages
            };
            self.driver.quiet(ctx.quiet);
            let reply = self.send(&Ask { model: &model, messages: &messages, tools: &tools, loaded_ctx, think: think_now, coding: false, one_slot: request::one_slot(&self.env.cfg), lc: self.env.cfg.get("llamacpp"), presets: self.env.cfg.get("qwenPresets") }, false);
            self.driver.quiet(false);
            let mut reply = reply?;
            // The rented model couldn't answer: the step is asked again here, fitted to this computer's memory.
            if reply.get("rentBack").is_some() {
                continue;
            }
            // Facts first: the quiet step's words are what he remembers. They go in a hidden note, never the chat, and the
            // checking starts (this step doesn't count against the job's steps).
            if ctx.quiet {
                ctx.quiet = false;
                let memory = js::slice(js::trim(reply["content"].as_str().unwrap_or("")), 1500);
                let memory = if memory.is_empty() { "(nothing written)".to_string() } else { memory };
                if let Some(f) = self.facts.as_mut() {
                    f.memory = memory.clone();
                }
                self.msgs.push(hidden(&words::FACTS_CHECK_NOTE.replace("{{WHO}}", &who).replace("{{MEMORY}}", &js::slice(&memory, 1500))));
                continue;
            }
            // A round with no tools offered runs no calls, even if the brain writes some anyway.
            if ctx.no_tools && calls_of(&reply).is_some() {
                if let Some(o) = reply.as_object_mut() {
                    o.remove("tool_calls");
                }
                if js::trim(reply["content"].as_str().unwrap_or("")).is_empty() {
                    let line = guards::out_of_steps_line(&ctx.trail, "I stopped there.");
                    self.driver.event(json!({ "type": "token", "text": line }));
                    reply["content"] = json!(line);
                }
            }
            // Bob PR 489 (brain-run-on.js): a tool call written as XML that never became a real call leaked into the reply
            // as text: ask again, twice at most.
            if !ctx.no_tools && calls_of(&reply).is_none() && ctx.leak_retries < 2 && super::text_calls::leaked_xml(reply["content"].as_str().unwrap_or("")) {
                ctx.leak_retries += 1;
                self.msgs.push(reply);
                self.msgs.push(hidden(super::text_calls::LEAK_NOTE));
                ctx.retrying = true;
                continue;
            }
            let said = reply["content"].as_str().unwrap_or("").to_string();
            self.msgs.push(reply);
            // assume.js: a decision made alone is kept for review; one rated too low goes back to look things up first.
            if jsre::test("decision|assum|confidence", "i", &said) {
                let sure = super::decisions::confidence_in(&said);
                let low = sure.filter(|n| *n < super::decisions::DECIDE_MIN);
                if let Some(n) = low.filter(|_| calls_of(&self.msgs[self.msgs.len() - 1]).is_none() && !ctx.no_tools && !plan_step && ctx.low_confidence < super::decisions::LOW_CONFIDENCE_TRIES) {
                    ctx.low_confidence += 1;
                    self.msgs.push(hidden(&super::decisions::low_confidence_note(n)));
                    ctx.retrying = true;
                    continue;
                }
                let list = super::decisions::decisions_in(&said);
                if !list.is_empty() {
                    self.driver.decided(sure, list);
                }
            }
            let mut ri = Some(self.msgs.len() - 1);
            let has_calls = calls_of(&self.msgs[self.msgs.len() - 1]).is_some();
            if has_calls {
                self.mend_calls(ctx, &tools)?;
                // Read what you were given: a question card before Bob has looked goes back once, with where to look.
                if let Some((named, _)) = ctx.read_first.filter(|_| !ctx.read_first_bounced && !facts::looked_local(&self.msgs[turn_start..])) {
                    let last = self.msgs.len() - 1;
                    if let Some(calls) = self.msgs[last]["tool_calls"].as_array_mut() {
                        for c in calls.iter_mut() {
                            if c.pointer("/function/name") == Some(&json!("ask_user")) && c.get("bounce").is_none() {
                                c["bounce"] = json!(if named { facts::read_first_bounce("the file or folder in the ask") } else { facts::LOOK_FIRST_BOUNCE.to_string() });
                                ctx.read_first_bounced = true;
                            }
                        }
                    }
                }
            }
            let last = self.msgs.len() - 1;
            if !js::trim(self.msgs[last]["content"].as_str().unwrap_or("")).is_empty() {
                let mut m = std::mem::take(&mut self.msgs[last]);
                self.driver.said(&mut m);
                self.msgs[last] = m;
            }
            step += 1;
            if !has_calls {
                match self.check_reply(ctx, &mut ri, turn_start, plan_step, phase)? {
                    Next::Again => {
                        step -= 1; // nudged(): a send-back isn't a step
                        continue;
                    }
                    Next::Done => return Ok(()),
                }
            }
            // Plan before big jobs: a big job waits for its plan card (plan.js planGate).
            let calls = self.msgs[self.msgs.len() - 1]["tool_calls"].as_array().cloned().unwrap_or_default();
            if let Some(hold) = self.driver.plan_gate(&calls)? {
                for c in &calls {
                    self.msgs.push(tool_message(c, &hold, None));
                }
                ctx.retrying = true;
                ctx.plan_holds += 1;
                if ctx.plan_holds <= 2 {
                    step -= 1; // a plan card's wait isn't a step
                }
                continue;
            }
            match self.tool_round(ctx, turn_start)? {
                Next::Done => return Ok(()),
                Next::Again => {}
            }
        }
    }

    /// The checks on a reply with no tool calls, in Node's order: Again for one more go, Done when it is the answer.
    fn check_reply(&mut self, ctx: &mut Ctx, ri: &mut Option<usize>, turn_start: usize, plan_step: bool, phase: Phase) -> Built<Next> {
        let who = who(&self.env.cfg);
        let content = |me: &Self, ri: &Option<usize>| ri.map(|i| me.msgs[i]["content"].as_str().unwrap_or("").to_string()).unwrap_or_default();
        // A company head isn't asked again: each ask costs money, and it doesn't need the push (docs/no-hobbles.md).
        let nudge_ok = !plan_step && crate::chat_heads::of_turn(&self.env.cfg).is_none();
        let text = content(self, ri);
        if !ctx.hands_did && !ctx.claim_checked && guards::claims_pc_action(&text) {
            // Said he did something on the PC that no tool did: say so, and one go to really do it.
            ctx.claim_checked = true;
            // His retry needs the Hands that are switched on, so add their tool groups now.
            let hands: Vec<String> = super::tools::data()["hands"].as_object().map(|h| h.keys().cloned().collect()).unwrap_or_default();
            if let Some(g) = ctx.groups.as_mut() {
                for id in &hands {
                    g.add(id);
                }
            }
            self.correct(ri, guards::CLAIM_CORRECTION, None);
            self.driver.strike("said it did something on this computer that no tool did");
            if nudge_ok {
                self.msgs.push(hidden(guards::CLAIM_NUDGE));
                ctx.retrying = true;
                self.driver.maybe_ask()?;
                return Ok(Next::Again);
            }
        }
        if !ctx.observe_checked && !self.msgs[turn_start..].iter().any(|m| m["role"] == "tool") && guards::claims_observation(&text) {
            ctx.observe_checked = true;
            self.correct(ri, guards::OBSERVE_CORRECTION, None);
            self.driver.strike("described something on this computer with no tool behind it");
            if nudge_ok {
                self.msgs.push(hidden(&guards::OBSERVE_NUDGE.replace("{{USER}}", &who)));
                ctx.retrying = true;
                self.driver.maybe_ask()?;
                return Ok(Next::Again);
            }
        }
        let empty = js::trim(&text).is_empty();
        if !empty {
            self.check_said(ctx, ri);
            // After "I can't" and one more go, one answer stays (cant-retry.js settleCant).
            if let Some((at, tools_then)) = ctx.cant_at.filter(|c| Some(c.0) != *ri) {
                ctx.cant_at = None;
                let ran = std::mem::take(&mut ctx.take_new) || self.msgs.iter().filter(|m| m["role"] == "tool").count() > tools_then;
                let first = self.msgs.remove(at);
                if let Some(i) = ri.as_mut() {
                    if *i > at {
                        *i -= 1;
                    }
                    if !ran {
                        self.msgs[*i]["content"] = first["content"].clone();
                    }
                }
            }
        }
        let text = content(self, ri);
        // Lightsmith's own: "I don't know" with nowhere left to look is an answer, and with somewhere left it is too soon.
        // The app looks once more itself, since models seldom do when told they may (docs/handoffs/lookup-unprompted.md).
        let unknown = !empty && guards::says_unknown(&text);
        if unknown && !ctx.looked_again && !ctx.no_tools && nudge_ok && phase != Phase::Plan {
            ctx.looked_again = true;
            if let Some((note, web)) = self.driver.look_again(&self.msgs[turn_start..]) {
                if let Some(g) = web.then(|| ctx.groups.as_ref().and_then(|g| g.group_of("web_search"))).flatten() {
                    ctx.groups.as_mut().unwrap().add(&g);
                }
                ctx.cant_retried = true;
                ctx.take_new = true;
                ctx.cant_at = ri.map(|i| (i, self.tool_count()));
                self.msgs.push(hidden(&note));
                ctx.retrying = true;
                self.driver.event(json!({ "type": "token", "text": "\n\n" }));
                return Ok(Next::Again);
            }
        }
        // A made-up answer beside a note from the library says nothing of not knowing: its names give it away.
        if !unknown && !empty && !ctx.looked_again && !ctx.no_tools && nudge_ok && phase != Phase::Plan {
            let before: Vec<Value> = self.msgs.iter().enumerate().filter(|(i, _)| Some(*i) != *ri).map(|(_, m)| m.clone()).collect();
            if let Some(note) = self.driver.made_up(&text, &before, turn_start) {
                ctx.looked_again = true;
                ctx.take_new = true;
                ctx.cant_at = ri.map(|i| (i, self.tool_count()));
                self.msgs.push(hidden(&note));
                ctx.retrying = true;
                self.driver.event(json!({ "type": "token", "text": "\n\n" }));
                return Ok(Next::Again);
            }
        }
        let says_cant = guards::says_cant(&text);
        if !empty && !ctx.cant_retried && says_cant && !guards::cant_reason(&text, &self.msgs[turn_start..]).is_empty() {
            ctx.cant_retried = true;
        }
        if !ctx.cant_retried && nudge_ok && says_cant {
            // 1.5.65: Web search is on and a link is there (this message or a recent one): open it and one more go.
            let url = if ctx.web_links && !ctx.link_opened && !js::trim(&text).is_empty() { facts::find_links(&self.text, 1).into_iter().next().or_else(|| facts::earlier_link(&self.msgs[..turn_start])) } else { None };
            if let Some(u) = url {
                ctx.cant_retried = true;
                ctx.cant_at = ri.map(|i| (i, self.tool_count()));
                self.open_link(ctx, &u)?;
                self.msgs.push(hidden(words::LINK_NUDGE));
                ctx.retrying = true;
                self.driver.event(json!({ "type": "token", "text": "\n\n" }));
                return Ok(Next::Again);
            }
            let groups = ctx.groups.as_mut().expect("groups are set");
            let missing = groups.missing();
            if !missing.is_empty() || empty {
                ctx.cant_retried = true;
                for g in &missing {
                    groups.add(g);
                }
                if !missing.is_empty() {
                    self.driver.event(json!({ "type": "tool", "name": "use_tools", "summary": "Trying again with all his tools" }));
                }
                if empty {
                    if let Some(i) = ri.take() {
                        self.msgs.remove(i);
                    }
                } else {
                    ctx.cant_at = ri.map(|i| (i, self.tool_count()));
                }
                self.msgs.push(hidden(if empty { guards::EMPTY_NUDGE } else { guards::CANT_NUDGE }));
                ctx.retrying = true;
                self.driver.event(json!({ "type": "token", "text": "\n\n" }));
                return Ok(Next::Again);
            }
        }
        if empty {
            // Still nothing after the retry: the end-of-turn check says what was really done, or the plain app note.
            self.check_turn(ctx, ri, false, plan_step);
            if !ctx.noted {
                if let Some(i) = ri.take() {
                    self.msgs.remove(i);
                }
                self.driver.event(json!({ "type": "correction", "text": guards::EMPTY_NOTE }));
                self.msgs.push(json!({ "role": "assistant", "content": "", "correction": guards::EMPTY_NOTE }));
            }
        } else if self.check_turn(ctx, ri, nudge_ok, plan_step) {
            // One answer stays, as after "I can't" (cant-retry.js). A reply corrected for a claim isn't kept.
            let corrected = ri.is_some_and(|i| self.msgs[i].get("correction").is_some());
            if !corrected && ctx.cant_at.is_none() {
                ctx.cant_at = ri.map(|i| (i, self.tool_count()));
            }
            ctx.retrying = true;
            return Ok(Next::Again);
        }
        let text = content(self, ri);
        if !empty && !ctx.hand_off_said && !ctx.no_tools {
            let groups = ctx.groups.as_ref().expect("groups are set");
            let need = guards::hand_off_promise(&self.text, &text, &|n| groups.usable(n));
            if !need.is_empty() {
                // hand-off-promise.js: no nudge (he has no tool for it); the Switch it on card goes up and the reply says
                // plainly that nothing was done.
                ctx.hand_off_said = true;
                ctx.promise_checked = true;
                if let Some(name) = self.driver.offer_hand(need)? {
                    let line = guards::hand_off_line(&name);
                    self.driver.event(json!({ "type": "token", "text": line }));
                    if let Some(i) = *ri {
                        self.msgs[i]["content"] = json!(format!("{text}{line}"));
                    }
                }
            }
        }
        // "I'll look that up." and nothing ran: one nudge to really do it.
        if !empty && !loop_help::off(&self.env.cfg, "promise") && !ctx.promise_checked && !ctx.no_tools && nudge_ok && guards::promises_action(&text) {
            ctx.promise_checked = true;
            self.msgs.push(hidden(guards::PROMISE_NUDGE));
            ctx.retrying = true;
            self.driver.event(json!({ "type": "token", "text": "\n\n" }));
            return Ok(Next::Again);
        }
        // Sent back once, he promised again and still called nothing: say plainly it wasn't done.
        if !empty && ctx.promise_checked && !ctx.hand_off_said && !ctx.promise_undone_said && !ctx.no_tools && guards::promises_action(&text) {
            ctx.promise_undone_said = true;
            self.driver.event(json!({ "type": "token", "text": guards::PROMISE_UNDONE_LINE }));
            if let Some(i) = *ri {
                self.msgs[i]["content"] = json!(format!("{text}{}", guards::PROMISE_UNDONE_LINE));
            }
        }
        // Read what you were given: an answer (or a question back) before Bob looked at the file or folder: one more go.
        if let Some((named, _)) = ctx.read_first.filter(|_| !empty && !ctx.read_first_nudged && !ctx.no_tools && nudge_ok && !facts::looked_local(&self.msgs[turn_start..])) {
            ctx.read_first_nudged = true;
            for n in ["read_file", "list_folder", "search_files", "office_read"] {
                if let Some(g) = ctx.groups.as_ref().and_then(|g| g.group_of(n)) {
                    ctx.groups.as_mut().unwrap().add(&g);
                }
            }
            if ctx.cant_at.is_none() {
                ctx.cant_at = ri.map(|i| (i, self.tool_count()));
            }
            self.msgs.push(hidden(&if named { facts::read_first_nudge("a file or folder in the ask", &who) } else { facts::look_first_nudge(&who) }));
            ctx.retrying = true;
            self.driver.event(json!({ "type": "token", "text": "\n\n" }));
            return Ok(Next::Again);
        }
        // Facts first: an answer to a question of fact with no look-up behind it: one more go to search, then answer again.
        if !empty && ctx.facts && self.facts.as_ref().is_some_and(|f| !f.nudged) && !ctx.no_tools && phase != Phase::Plan && nudge_ok && !facts::looked_up_web(&self.msgs[turn_start..]) {
            if let Some(f) = self.facts.as_mut() {
                f.nudged = true;
            }
            if let Some(g) = ctx.groups.as_ref().and_then(|g| g.group_of("web_search")) {
                ctx.groups.as_mut().unwrap().add(&g);
            }
            if ctx.cant_at.is_none() {
                ctx.cant_at = ri.map(|i| (i, self.tool_count()));
            }
            self.msgs.push(hidden(&words::FACTS_SEARCH_NUDGE.replace("{{WHO}}", &who)));
            ctx.retrying = true;
            self.driver.event(json!({ "type": "token", "text": "\n\n" }));
            return Ok(Next::Again);
        }
        // A note came while the answer was written: it goes in once more, and the job says what changes (noteAfterAnswer).
        if !ctx.note_redo && self.driver.notes_waiting() {
            ctx.note_redo = true;
            let (notes, typed) = self.driver.take_notes();
            self.msgs.push(hidden(&super::job_helps::note_after_answer(&notes, &who, typed)));
            self.driver.event(json!({ "type": "announce", "text": super::job_helps::note_got_line(&notes) }));
            return Ok(Next::Again);
        }
        // Jobs, Run tests after code edits: before Bob says done, the project's tests once.
        if !ctx.no_tools && nudge_ok && !ctx.tests_nudged && ctx.tested_after_edit == Some(false) && super::job_helps::on(&self.env.cfg, "runTests") && !tools::off_tools(self.env)?.contains("run_command") {
            if let Some(t) = ctx.code_edits.last().and_then(|f| super::job_helps::test_command_for(f, &self.env.home_dir)) {
                ctx.tests_nudged = true;
                if let Some(g) = ctx.groups.as_ref().and_then(|g| g.group_of("run_command")) {
                    ctx.groups.as_mut().unwrap().add(&g);
                }
                self.msgs.push(hidden(&super::job_helps::tests_note(&who, &t)));
                ctx.retrying = true;
                self.driver.event(json!({ "type": "token", "text": "\n\n" }));
                return Ok(Next::Again);
            }
        }
        // Facts first: no source was read (every look-up failed or was blocked, or none ran), and the answer doesn't say
        // so: the app says it, under the answer. Not on a Max plan or a middle step.
        if ctx.facts && !matches!(phase, Phase::Plan | Phase::Do | Phase::Fix) {
            let text = content(self, ri);
            let corrected = ri.is_some_and(|i| self.msgs[i].get("correction").is_some());
            if !facts::web_source_read(&self.msgs[turn_start..]) && !corrected && !facts::says_unchecked(&text) {
                self.correct(ri, words::FACTS_UNCHECKED, None);
            }
        }
        // The answer: said but not done, the record, a tool set aside.
        self.check_said(ctx, ri);
        self.check_record(ctx, ri);
        self.after_answer(ctx, ri);
        Ok(Next::Done)
    }

    /// brain-run-on.js afterAnswer and offerToolFix: the sources and the confidence line, the receipt, and a tool set
    /// aside offered for fixing, under the answer.
    fn after_answer(&mut self, ctx: &mut Ctx, ri: &Option<usize>) {
        let content = |me: &Self, ri: &Option<usize>| ri.map(|i| me.msgs[i]["content"].as_str().unwrap_or("").to_string()).unwrap_or_default();
        // Jobs helpers: the sources and the confidence line go under the answer and stay in the chat.
        let add = super::job_helps::after_answer(&self.env.cfg, &ctx.web, &content(self, ri));
        if !add.is_empty() {
            self.driver.event(json!({ "type": "token", "text": add }));
            if let Some(i) = *ri {
                let c = self.msgs[i]["content"].as_str().unwrap_or("").to_string();
                self.msgs[i]["content"] = json!(format!("{c}{add}"));
            }
        }
        if let (Some(r), Some(i)) = (self.driver.answered(), *ri) {
            self.msgs[i]["receipt"] = r;
        }
        let off = self.driver_struck();
        if !off.is_empty() && !ctx.fix_offered {
            ctx.fix_offered = true;
            let line = guards::fix_offer(&off);
            self.driver.event(json!({ "type": "token", "text": format!("\n\n{line}") }));
            if let Some(i) = *ri {
                let c = self.msgs[i]["content"].as_str().unwrap_or("").to_string();
                self.msgs[i]["content"] = json!(format!("{c}\n\n{line}"));
            }
        }
    }

    /// brain-run-on.js openLink: the app opens a link itself (a normal fetch_page step, its tool line included) and the
    /// call and its result go into the chat as if the brain had asked for it (no call id, no ok).
    fn open_link(&mut self, ctx: &mut Ctx, url: &str) -> Built<()> {
        ctx.link_opened = true;
        let call = json!({ "function": { "name": "fetch_page", "arguments": { "url": url } } });
        self.driver.groups_now(&ctx.groups.as_ref().map(|g| g.loaded.clone()).unwrap_or_default());
        let res = self.driver.tool(&call, &self.msgs)?;
        if !res.text.starts_with("Error:") {
            ctx.opened_urls.push(facts::link_key(url));
        }
        self.msgs.push(json!({ "role": "assistant", "content": "", "tool_calls": [call] }));
        self.msgs.push(json!({ "role": "tool", "tool_name": "fetch_page", "content": res.text }));
        Ok(())
    }

    /// brain-tool-runs.js runTool's own checks before a tool runs, then the driver's run.
    fn run_tool(&mut self, ctx: &Ctx, call: &Value) -> Built<Ran> {
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        // 1.5.207: part 1 of a page the app already opened this turn is in the chat above.
        if name == "fetch_page" && ctx.opened_urls.contains(&facts::link_key(&js::string(args.get("url")))) && js::number(args.get("part")).partial_cmp(&1.0) != Some(std::cmp::Ordering::Greater) && !js::truthy(args.get("find")) {
            return Ok(Ran { text: ALREADY_OPEN.into(), ..Default::default() });
        }
        self.driver.groups_now(&ctx.groups.as_ref().map(|g| g.loaded.clone()).unwrap_or_default());
        self.driver.tool(call, &self.msgs)
    }

    fn driver_struck(&self) -> Vec<String> {
        self.driver.struck()
    }

    fn tool_count(&self) -> usize {
        self.msgs.iter().filter(|m| m["role"] == "tool").count()
    }

    /// A correction shown under the reply (and kept with it): `kind` as the event says it.
    fn correct(&mut self, ri: &Option<usize>, note: &str, kind: Option<&str>) {
        let mut ev = json!({ "type": "correction", "text": note });
        if let Some(k) = kind {
            ev["kind"] = json!(k);
        }
        self.driver.event(ev);
        if let Some(i) = *ri {
            let had = self.msgs[i].get("correction").and_then(Value::as_str).map(str::to_string);
            self.msgs[i]["correction"] = json!(match had {
                Some(h) => format!("{h} {note}"),
                None => note.to_string(),
            });
        }
    }

    /// brain-setup-offers.js checkSaid: a switch said to be on that is off, a message said to be sent, a look-up said
    /// to be done, with nothing behind it.
    fn check_said(&mut self, ctx: &mut Ctx, ri: &Option<usize>) {
        let Some(i) = *ri else { return };
        if self.msgs[i].get("correction").is_some() || ctx.said_checked {
            return;
        }
        ctx.said_checked = true;
        let mut off: Vec<guards::Off> = tools::switches_off(self.env)
            .into_iter()
            .map(|s| {
                let r#where = match s.key.as_str() {
                    _ if s.held => "the \u{270b} Hands switch on the chat page",
                    "web" => super::house::WEB_PLACE,
                    "workshop" => "Settings, Other apps",
                    _ => "Settings, Hands",
                };
                guards::Off { key: s.key, name: s.name, r#where: r#where.into(), words: None }
            })
            .collect();
        off.extend(guards::more_switches_off(&self.env.cfg));
        let text = self.msgs[i]["content"].as_str().unwrap_or("").to_string();
        let pending: std::collections::HashSet<String> = self.driver.pending().into_iter().collect();
        if let Some((kind, note)) = guards::said_not_done(&text, &ctx.actions, &off, &pending) {
            let kind = if kind == "switch" { "setting".to_string() } else { kind };
            self.driver.event(json!({ "type": "correction", "text": note, "kind": kind }));
            self.msgs[i]["correction"] = json!(note);
        }
    }

    /// brain-setup-offers.js checkRecord: the answer against the turn's record.
    fn check_record(&mut self, ctx: &mut Ctx, ri: &Option<usize>) {
        let Some(i) = *ri else { return };
        if self.msgs[i].get("correction").is_some() || ctx.record_checked {
            return;
        }
        ctx.record_checked = true;
        let chat: Vec<String> = self.msgs.iter().enumerate().filter(|(j, m)| *j != i && (m["role"] == "user" || m["role"] == "tool")).map(|(_, m)| hats_text(m)).collect();
        let chat = chat[chat.len().saturating_sub(40)..].to_vec();
        let text = self.msgs[i]["content"].as_str().unwrap_or("").to_string();
        if let Some(v) = guards::check_record(&text, &ctx.actions, &ctx.seen, &chat, super::self_help::tool_on(&self.env.cfg, "honestNothing")) {
            let note = v.notes.join(" ");
            self.driver.event(json!({ "type": "correction", "text": note, "kind": v.kinds[0] }));
            self.msgs[i]["correction"] = json!(note);
            if v.strike {
                self.driver.strike("said it did something no step did");
            }
        }
    }

    /// brain-tool-runs.js checkTurn: what the user asked for, against what happened. True for one more go.
    fn check_turn(&mut self, ctx: &mut Ctx, ri: &Option<usize>, again: bool, plan_step: bool) -> bool {
        if plan_step {
            return false;
        }
        let text = ri.map(|i| self.msgs[i]["content"].as_str().unwrap_or("").to_string()).unwrap_or_default();
        let who = who(&self.env.cfg);
        let groups = ctx.groups.clone().expect("groups are set");
        let driver = &*self.driver;
        let usable = |n: &str| groups.usable(n);
        let exists = |p: &str| driver.exists(p);
        let view = guards::TurnView { who: &who, turn_text: &self.text, expect: ctx.expect.as_ref(), actions: &ctx.actions, outputs: 0, nudged: ctx.nudged > 0, claim_checked: ctx.claim_checked, steps_asked: &ctx.steps_asked, usable: &usable, exists: &exists, tool_help: loop_help::checks_on(&self.env.cfg) };
        let Some(v) = guards::after_turn(&view, &text) else { return false };
        let kind = v.strike.then_some("claims");
        if v.strike {
            let d = v.note.clone().or_else(|| v.nudge.clone()).unwrap_or_default();
            self.driver.strike(&d);
        }
        if let Some(nudge) = v.nudge.as_ref().filter(|_| again && ctx.nudged == 0) {
            ctx.nudged += 1;
            if let Some(note) = &v.note {
                self.correct(ri, note, kind);
            }
            let g = ctx.groups.as_mut().expect("groups are set");
            for id in &v.groups {
                g.add(id);
            }
            self.msgs.push(hidden(nudge));
            self.driver.event(json!({ "type": "token", "text": "\n\n" }));
            return true;
        }
        if let Some(note) = &v.note {
            self.correct(ri, note, kind);
            ctx.noted = true;
        }
        false
    }

    /// loop-help.js fixCalls and brain.js notOffered on a reply's calls: mended where that's sure, sent back otherwise.
    fn mend_calls(&mut self, ctx: &mut Ctx, offered: &[Value]) -> Built<()> {
        let last = self.msgs.len() - 1;
        let groups = ctx.groups.clone().expect("groups are set");
        // Node mends against brain.tools' own schemas: use_tools's enum there is still its "{{GROUP_IDS}}" marker, so
        // a group in other capitals goes through as written (use_tools lowercases it itself).
        let schema = |n: &str| -> Option<Value> {
            tools::schema_for(self.env, n).ok().flatten().map(|s| s["function"].clone())
        };
        let mut calls = self.msgs[last]["tool_calls"].as_array().cloned().unwrap_or_default();
        mend(&self.env.cfg, &mut calls, &schema, &mut ctx.bounced)?;
        let names: Vec<&str> = offered.iter().filter_map(|t| t.pointer("/function/name").and_then(Value::as_str)).collect();
        for c in calls.iter_mut() {
            let name = c.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
            if c.get("bounce").is_some() || names.contains(&name.as_str()) || run_tools::is_look(&name) {
                continue;
            }
            if ctx.no_tools {
                c["bounce"] = json!("(Not run: no tools are offered for this step. Answer with what you have.)");
            } else if !tools::all_names().iter().any(|n| *n == name) {
                // brain-prompting.js notOffered: a name that is no tool at all is left to the run (its unknown-tool error).
                continue;
            } else if groups.group_of(&name).is_none() {
                // Item 173: a tool this job can't be offered goes back unrun (brain.js NOT_OFFERED). A tool from a group
                // the job can have but hasn't added yet still runs.
                c["bounce"] = json!(not_offered(&name));
            }
        }
        self.msgs[last]["tool_calls"] = Value::Array(calls);
        Ok(())
    }

    /// One round of tool calls (brain-run-on.js): every call runs (Bob ran at most 6; guards.rs MAX_CALLS_PER_REPLY), look-ups side by side, the repeat guard, hints after
    /// errors, then the progress guards. Done when the turn ends here.
    fn tool_round(&mut self, ctx: &mut Ctx, _turn_start: usize) -> Built<Next> {
        let who = who(&self.env.cfg);
        let last = self.msgs.len() - 1;
        let mut calls = self.msgs[last]["tool_calls"].as_array().cloned().unwrap_or_default();
        let mut dropped: Vec<Value> = Vec::new();
        if calls.len() > guards::MAX_CALLS_PER_REPLY {
            dropped = calls.split_off(guards::MAX_CALLS_PER_REPLY);
        }
        // Calls past the ceiling leave the saved reply too (Node cuts reply.tool_calls); bounce and fixed marks stay on it.
        self.msgs[last]["tool_calls"] = Value::Array(calls.clone());
        // 1.5.41: two or more OKs in this reply go on one card (together.js askTogether), before anything runs.
        self.driver.together(&calls)?;
        // Two or more look-ups in one reply run side by side (brain-prompting.js lookTogether): their "tool" lines first.
        let mut early: HashMap<usize, Ran> = HashMap::new();
        {
            let mut seen_keys: Vec<String> = Vec::new();
            let picked: Vec<usize> = calls
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    let name = c.pointer("/function/name").and_then(Value::as_str).unwrap_or("");
                    if c.get("bounce").is_some() || !TOGETHER.contains(&name) {
                        return false;
                    }
                    let key = key_of(c);
                    if seen_keys.contains(&key) || ctx.calls_seen.contains_key(&key) || ctx.pages_read.contains(&key) || ctx.repeat_stop {
                        return false;
                    }
                    seen_keys.push(key);
                    true
                })
                .map(|(i, _)| i)
                .collect();
            if picked.len() >= 2 && !loop_help::off(&self.env.cfg, "together") {
                for i in picked {
                    let r = self.run_tool(ctx, &calls[i])?;
                    early.insert(i, r);
                }
            }
        }
        let (mut ran, mut fresh, mut failed) = (0, 0, 0);
        let mut browser_ran = false;
        let mut ended = false;
        let mut switching: Option<(String, String)> = None;
        for (i, call) in calls.iter().enumerate() {
            let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
            let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
            if self.driver.stopped() {
                self.msgs.push(json!({ "role": "tool", "tool_name": name, "content": "(Not run: Stop was pressed.)" }));
                continue;
            }
            // 1.5.41: once a new session is picked, the rest of this round waits for it (the job runs again there).
            if switching.is_some() {
                self.msgs.push(tool_message(call, "(Not done yet: you are switching session first.)", None));
                continue;
            }
            if ctx.repeat_stop {
                self.msgs.push(tool_message(call, "(Not run: the turn stopped after the same call came three times.)", None));
                continue;
            }
            if name != "use_tools" {
                if let Some(g) = ctx.groups.as_ref().and_then(|g| g.group_of(&name)) {
                    ctx.groups.as_mut().unwrap().add(&g);
                    if !ctx.used.contains(&g) {
                        ctx.used.push(g);
                    }
                }
            }
            // The repeat guard's key: "moon size" = "size of the moon?" (nearKey), unless that helper is off.
            let key = if loop_help::off(&self.env.cfg, "near") { guards::call_key(&name, &args) } else { key_of(call) };
            let volatile = VOLATILE.contains(&name.as_str());
            let doing = (DOING_TOOLS.contains(&name.as_str()) || super::tools::hand_tool(&name)) && !volatile;
            let look_again = LOOK_AGAIN.contains(&name.as_str());
            let again = if volatile || look_again { "new" } else { repeat_check(&mut ctx.calls_seen, &key) };
            let mut ran_it = false;
            let mut ok: Option<bool> = None;
            let text: String;
            let before = self.driver.before();
            if !crate::mesh_jobs::may_use(&self.env.cfg, &name) {
                text = crate::mesh_jobs::not_here(&self.env.cfg);
            } else if let Some(b) = call.get("bounce").and_then(Value::as_str) {
                text = b.to_string();
            } else if let Some(note) = super::handoff::done_before(&before, &name, &args) {
                // Item 245: this exact action finished before Bob restarted (or the job paused). It isn't done twice.
                text = note;
            } else if again == "stop" {
                ctx.repeat_stop = true;
                text = "(Not run: this exact call came three times this turn, so the turn has stopped.)".into();
            } else if doing && !look_again && ctx.last_doing.as_ref().is_some_and(|d| d.0 == key) {
                text = format!("(Not done again: that exact call just ran. Its result: {}) Report that result; don't repeat the call.", js::slice(&ctx.last_doing.as_ref().unwrap().1, 300));
                ctx.repeat_skips += 1;
            } else if name == "fetch_page" && ctx.pages_read.contains(&key) {
                text = PAGE_AGAIN.into();
                ctx.repeat_skips += 1;
            } else if again == "repeat" {
                text = guards::repeat_note(&ctx.calls_seen.get(&key).map(|e| e.1.clone()).unwrap_or_default());
                ctx.repeat_skips += 1;
            } else {
                let res = match early.remove(&i) {
                    Some(r) => r,
                    None if name == "ask_specialist" => self.ask_specialist(ctx, call)?,
                    None if name == "work_on_repo" => self.work_on_repo(call)?,
                    None if name == "edit_my_message" => self.edit_own(call)?,
                    None => self.run_tool(ctx, call)?,
                };
                if res.ends_turn {
                    ended = true;
                }
                ran += 1;
                ran_it = true;
                if let Some(a) = res.action.clone() {
                    ctx.actions.push(a);
                }
                if let Some(s) = res.seen.clone() {
                    ctx.seen.push(s);
                }
                let mut t = res.text.clone();
                ctx.web.after(&name, &args, &run_tools::unmark(&t));
                // receiptAfter's code record, for Run tests after code edits.
                let raw = run_tools::unmark(&t);
                if !super::job_helps::failed(raw) {
                    if name == "write_file" || name == "edit_file" {
                        ctx.code_edits.push(js::string_or_empty(args.get("path")));
                        ctx.tested_after_edit = Some(false);
                    }
                    if name == "run_command" {
                        ctx.tested_after_edit = Some(true);
                    }
                }
                // noteNo: a "no" is kept for the whole chat.
                if super::job_helps::on(&self.env.cfg, "rememberNo") && raw.contains("said no") {
                    let what = run_tools::summary(&name, &args).unwrap_or_else(|_| name.clone());
                    let why = self.driver.deny_note();
                    ctx.noes.push(super::job_helps::no_note(&who, &super::job_helps::clip(&what, 160), &why));
                }
                let was = ctx.progress.record(&key, &t);
                ctx.progress.refusal(&t);
                if was == "new" {
                    fresh += 1;
                }
                if name == "browser_act" && run_tools::unmark(&t).starts_with("Done:") {
                    browser_ran = true;
                }
                if t.starts_with("Error:") {
                    failed += 1;
                }
                // Going back to the same page (the same list for each ticket) isn't a loop; the cycle and "nothing new"
                // guards still catch a real one.
                if was == "same" && !volatile && !name.starts_with("browser_") {
                    ctx.repeat_skips += 1;
                }
                // trailOf: a short record of the turn's calls for an ending.
                let bad = t.starts_with("Error:");
                if !doing && !bad {
                    ctx.trail.looked += 1;
                } else {
                    let say = run_tools::summary(&name, &args).unwrap_or_else(|_| name.clone());
                    if bad {
                        ctx.trail.failed.push(say);
                    } else if !jsre::test(r"said no|Not done", "i", &t) {
                        ctx.trail.done.push(say);
                    }
                }
                if !res.whole && !res.hinted && bad && !loop_help::off(&self.env.cfg, "hint") {
                    t.push_str(&guards::error_hint(&name, &t));
                }
                if name == "fetch_page" && !ctx.pages_read.contains(&key) {
                    ctx.pages_read.push(key.clone());
                }
                // The window or page was looked at again: the same step may be right a second time (Next page, read,
                // Next page), so the last step's "just ran" note no longer applies (Models issue 186).
                if name == "browser_read" || name == "app_look" {
                    ctx.last_doing = None;
                }
                if doing || super::tools::hand_tool(&name) {
                    ctx.calls_seen.clear();
                }
                if !volatile && !look_again {
                    ctx.calls_seen.insert(key.clone(), (1, t.clone()));
                }
                if doing {
                    let failed_now = match res.ok {
                        Some(o) => !o,
                        None => t.starts_with("Error:"),
                    };
                    if !res.whole {
                        if failed_now && !ctx.done_this_turn.is_empty() {
                            let last2: Vec<String> = ctx.done_this_turn[ctx.done_this_turn.len().saturating_sub(2)..].iter().map(|x| js::slice(x, 160)).collect();
                            t.push_str(&format!(" (Earlier this turn this worked: {}. Tell {who} what really happened: what worked, then what failed.)", last2.join(" / ")));
                        }
                        if failed_now {
                            t = t.replace(&guards::strike_note(&name, &who), "") + &if ctx.alt_tried { guards::alt_route_done(&who) } else { guards::alt_route_nudge(&who) };
                        }
                    }
                    if failed_now && !ctx.alt_tried {
                        ctx.alt_tried = true;
                        // The other routes need their tools: the switched-on Hands and the documents group.
                        let hands: Vec<String> = super::tools::data()["hands"].as_object().map(|h| h.keys().cloned().collect()).unwrap_or_default();
                        for id in hands.iter().map(String::as_str).chain(["documents"]) {
                            ctx.groups.as_mut().unwrap().add(id);
                        }
                    }
                    if !failed_now && !t.contains("said no") {
                        ctx.done_this_turn.push(format!("{name}: {t}"));
                    }
                    ctx.last_doing = Some((key.clone(), t.clone()));
                }
                if super::tools::hand_tool(&name) && !t.starts_with("Error:") && !t.contains("said no") {
                    ctx.hands_did = true;
                }
                if name == "use_tools" {
                    let id = args.get("group").map(|g| js::string(Some(g))).unwrap_or_default().to_lowercase();
                    let id = js::trim(&id).to_string();
                    ctx.groups.as_mut().unwrap().add(&id);
                    if ctx.groups.as_ref().is_some_and(|g| g.has(&id)) && !ctx.used.contains(&id) {
                        ctx.used.push(id);
                    }
                }
                ok = res.ok;
                text = t;
            }
            if !ran_it {
                ctx.progress.skipped(&key);
            }
            let ok = if call.get("bounce").is_some() { Some(false) } else { ok };
            self.msgs.push(tool_message(call, &text, ok));
            // pick_session picked a session: the turn ends here and the job runs again in it (live.rs run_job).
            if switching.is_none() && ran_it {
                if let Some((id, why)) = self.driver.switch_to() {
                    if !ended {
                        ended = true;
                        self.driver.event(json!({ "type": "announce", "text": super::auto_session::switch_line(&id, &why, "bob") }));
                    }
                    switching = Some((id, why));
                }
            }
        }
        // Jobs, Remember a "no": after the round's results, so it lasts the whole chat.
        for content in std::mem::take(&mut ctx.noes) {
            let mut m = hidden(&content);
            m["no"] = json!(true);
            self.msgs.push(m);
        }
        if !dropped.is_empty() {
            self.msgs.push(hidden(&guards::dropped_note(&dropped, guards::MAX_CALLS_PER_REPLY)));
        }
        if ctx.repeat_stop {
            // The third identical call: stop plainly instead of using up the steps.
            self.driver.event(json!({ "type": "token", "text": format!("\n\n{}", guards::REPEAT_STOP_LINE) }));
            if !self.effort.careful() {
                self.driver.event(json!({ "type": "stuck" }));
            }
            self.msgs.push(json!({ "role": "assistant", "content": guards::REPEAT_STOP_LINE }));
            return Ok(Next::Done);
        }
        if ctx.repeat_skips >= guards::REPEATS_THEN_ANSWER && !ctx.no_tools {
            ctx.no_tools = true;
            self.msgs.push(hidden(guards::ANSWER_NOW_NUDGE));
            self.driver.event(json!({ "type": "announce", "text": "(I stopped using tools: I kept asking for things I already had. Here's what I have.)" }));
        }
        // Lightsmith (Models issue 186): a round in which a browser step really ran is progress even when every result
        // was seen before, as when a form is filled in again after the site said "try again"; a few rounds in a row
        // at most, so clicking in circles still ends.
        if fresh > 0 {
            ctx.browser_again = 0;
        } else if browser_ran && ctx.browser_again < BROWSER_AGAIN {
            fresh = 1;
            ctx.browser_again += 1;
        }
        if !ctx.no_tools {
            let why = ctx.progress.round(ran, fresh, failed);
            if !why.is_empty() && !ctx.wrapped {
                ctx.wrapped = true;
                ctx.no_tools = true;
                ctx.last_round = true;
                self.msgs.push(hidden(&guards::wrap_note(why, &who)));
                self.driver.event(json!({ "type": "announce", "text": guards::loud_line(why) }));
            }
        }
        if let Some((id, why)) = switching {
            // 1.5.41: the turn ends here; the job's end changes the session and puts it back at the front of the line.
            self.msgs.push(json!({ "role": "assistant", "content": super::auto_session::switch_line(&id, &why, "bob") }));
            return Ok(Next::Done);
        }
        if ended {
            // The hat's answer was already shown: it stays in the chat as the answer, and what the hat did rides on
            // its tool result (brain-run-on.js), out of the chat's view.
            let last = self.msgs.len() - 1;
            let content = self.msgs[last]["content"].clone();
            self.msgs.push(json!({ "role": "assistant", "content": content }));
            let notes = std::mem::take(&mut ctx.hat_notes);
            if !notes.is_empty() {
                let c = self.msgs[last]["content"].as_str().unwrap_or("").to_string();
                self.msgs[last]["content"] = json!(format!("{c}\n\n{notes}"));
            }
            let ri = Some(self.msgs.len() - 1);
            self.check_turn(ctx, &ri, false, false);
            self.after_answer(ctx, &ri);
            return Ok(Next::Done);
        }
        // 1.5.20: a picture or clip that was all the user asked for is shown with a short line, instead of loading the
        // brain back onto the card just to say "here it is" (brain-words.js quickHandBack).
        if let Some(quick) = super::making::quick_hand_back(&self.env.cfg, &self.driver.painted(), &calls, ctx.expect.as_ref(), &self.text) {
            let said = !js::trim(self.msgs[last]["content"].as_str().unwrap_or("")).is_empty();
            self.driver.event(json!({ "type": "token", "text": format!("{}{quick}", if said { "\n\n" } else { "" }) }));
            self.msgs.push(json!({ "role": "assistant", "content": quick }));
            let ri = Some(self.msgs.len() - 1);
            self.check_turn(ctx, &ri, false, false);
            return Ok(Next::Done);
        }
        self.driver.event(json!({ "type": "token", "text": "\n\n" }));
        Ok(Next::Again)
    }

    /// ask_specialist (tools.js): a focused job handed to a specialist hat. Its answer goes straight to the person and
    /// ends the turn.
    fn ask_specialist(&mut self, ctx: &mut Ctx, call: &Value) -> Built<Ran> {
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        let hat = js::string_or_empty(args.get("hat"));
        let task = js::string_or_empty(args.get("task"));
        self.driver.own_tool_start(call)?;
        let text = self.run_hat(ctx, &hat, &task)?;
        let ok = !text.starts_with("Error:");
        self.driver.own_tool_end(call, &text, ok);
        Ok(Ran { action: Some(guards::Action::new("ask_specialist", &args, ok, &text)), seen: ok.then(|| text.clone()), text, ok: Some(ok), ends_turn: ok, ..Default::default() })
    }

    /// edit_my_message (edit-own.js editOwnTool): changes one of his own earlier messages in this chat. The chat is
    /// the turn's own messages, so the change is saved with the turn; the window shows it as edited.
    fn edit_own(&mut self, call: &Value) -> Built<Ran> {
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        self.driver.own_tool_start(call)?;
        let text = if !super::quick::edit_own_on(&self.env.cfg) {
            "Error: \"Edit his own messages\" is off, so you can't change what you said. Say the fix in your reply instead.".to_string()
        } else {
            let now = self.driver.now_ms();
            match super::quick::apply_edit(&mut self.msgs, &args, now, &super::live::new_msg_id) {
                Err(e) => format!("Error: {e}"),
                Ok(e) => {
                    let m = &self.msgs[e.at];
                    self.driver.event(json!({ "type": "edited", "id": m["id"], "text": e.after, "before": e.before, "was": m["was"], "edits": m["edits"] }));
                    super::quick::CHANGED.to_string()
                }
            }
        };
        let ok = !text.starts_with("Error:");
        self.driver.own_tool_end(call, &text, ok);
        Ok(Ran { action: Some(guards::Action::new("edit_my_message", &args, ok, &text)), text, ok: Some(ok), ..Default::default() })
    }

    /// work_on_repo (tools.js): a change to one of the user's repositories, made by the coding hat in the code copy as a
    /// managed job (repo_work.rs). Its answer goes straight to the person and ends the turn; a check that fails before
    /// the job starts is an error for the chat brain.
    fn work_on_repo(&mut self, call: &Value) -> Built<Ran> {
        let args = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        self.driver.own_tool_start(call)?;
        let text = match self.repo_job(&args)? {
            Ok(t) => t,
            Err(e) => format!("Error: {e}"),
        };
        let ok = !text.starts_with("Error:");
        self.driver.own_tool_end(call, &text, ok);
        Ok(Ran { action: Some(guards::Action::new("work_on_repo", &args, ok, &text)), seen: ok.then(|| text.clone()), text, ok: Some(ok), ends_turn: ok, ..Default::default() })
    }

    /// tools.js t.work_on_repo run: the checks, the brain, then self-work-plan.js runManaged. The inner Err is the
    /// tool's own error message.
    fn repo_job(&mut self, args: &Value) -> Built<Result<String, String>> {
        use super::repo_work as rw;
        let env = self.env;
        let cfg = &env.cfg;
        let user = who(cfg);
        let where_ = "Settings, Agent, Work on repositories";
        if cfg.pointer("/selfWork/enabled") != Some(&Value::Bool(true)) {
            return Ok(Err(format!("Working on repositories is off. It's in {where_}.")));
        }
        let which = js::string_or_empty(args.get("repo"));
        let Some(repo) = rw::repo_named(cfg, &which) else {
            let names: Vec<String> = rw::repos_of(cfg).into_iter().map(|r| r.name).collect();
            return Ok(Err(format!("There's no repository called \"{which}\". The list: {}. Add one in {where_}.", names.join(", "))));
        };
        if repo.own {
            // Bob's own app as a repository; Lightsmith's own code is added by its link like any other.
            return Ok(Err(format!("Lightsmith's own code isn't offered as a repository here. Add its repository by its link in {where_}, then make its code copy.")));
        }
        let inn = cfg.get("innDir").and_then(Value::as_str).unwrap_or("").to_string();
        let dir = rw::code_copy_dir(&inn, &repo);
        if inn.is_empty() || !std::path::Path::new(&dir).join(".git").exists() {
            return Ok(Err(format!("There's no code copy of {} to work on yet. Press \"Make the code copy\" next to it in {where_}.", repo.name)));
        }
        let job = js::string_or_empty(args.get("job"));
        if job.trim().is_empty() {
            return Ok(Err("Say what to change.".into()));
        }
        let (pick, missing) = crate::settings::repo_job_brain(cfg);
        let Some((model, model_name)) = pick else {
            return Ok(Err(match missing {
                Some(m) => format!("The model picked for these jobs, {m}, isn't downloaded yet. Get it in Models, or pick another in {where_}."),
                None => format!("There's no model for this job on this computer yet. Pick one in {where_}, or get one in Models."),
            }));
        };
        let run_on = tools::hand_on(env, "run");
        let found = |p: &str| env.machine.as_ref().is_some_and(|m| m.on_path(&if env.os == super::Os::Win { format!("{p}.exe") } else { p.to_string() }).is_some());
        // Bob fetched his own Git (and Node.js for a repository with a package.json) when they were missing, in Node.
        // Lightsmith ships neither: with no Git the job can't branch or commit, so it says how to get Git; with no
        // Node.js a JavaScript repository's checks can't run, so the job goes on and the report says so.
        if run_on && !found("git") {
            let platform = match env.os {
                super::Os::Win => "win32",
                super::Os::Mac => "darwin",
                _ => "linux",
            };
            return Ok(Err(crate::code_copy::git_help(platform).replace(", then press Make the code copy again.", ", then ask again.")));
        }
        let no_node = run_on && std::path::Path::new(&dir).join("package.json").exists() && !found("node");
        let want = rw::self_ctx(cfg);
        // The engine launcher fits the brain at this size or the most the computer holds; the line names the size asked.
        let missing_note = missing.map(|m| format!(" ({m}, the one picked, isn't downloaded yet)")).unwrap_or_default();
        self.driver.event(json!({ "type": "announce", "text": format!("Working on {} in the code copy at {dir}, on {model_name}{missing_note} with {} of memory (Long memory). Every change shows its card.", repo.name, crate::place::ctx_label(want)) }));
        if cfg.pointer("/selfWork/helpers") == Some(&Value::Bool(true)) {
            // Bob-Net helpers (other computers taking tasks) aren't ported: the job runs here alone, and says so.
            self.driver.event(json!({ "type": "announce", "text": "Helpers on other computers aren't available yet, so this job runs on this computer alone." }));
        }
        let iso = js::iso_time((self.clock.start_ms + self.clock.step_ms * self.clock.sent) as f64);
        let saved = std::fs::read_to_string(std::path::Path::new(&inn).join("own-code").join(format!("{}.json", repo.id))).ok();
        let base = rw::base_of(saved.as_deref());
        let mut parts = rw::parts(&job, &repo, &dir, &rw::patch_dir(&inn, &repo), &base, &iso[..10], run_on, &user);
        if no_node {
            let brief = format!("{}\n{}", parts.brief, rw::NO_NODE);
            parts.wrap_up = parts.wrap_up.replacen(&parts.brief, &brief, 1);
            parts.brief = brief;
        }
        let file = rw::notes_file(&inn, &repo, &rw::job_id(&job, &iso));
        Ok(Ok(self.run_managed(&repo, &job, &parts, run_on, &model, want, &file)?))
    }

    /// self-work-plan.js runManaged without helpers: setup, plan, each task from the notes, then the wrap-up.
    #[allow(clippy::too_many_arguments)]
    fn run_managed(&mut self, repo: &super::repo_work::Repo, job: &str, parts: &super::repo_work::Parts, run_on: bool, model: &str, want: u64, file: &str) -> Built<String> {
        use super::repo_work as rw;
        let mut tasks: Vec<rw::Task> = Vec::new();
        let mut learned: Vec<String> = Vec::new();
        let save = |tasks: &[rw::Task], learned: &[String]| {
            let p = std::path::Path::new(file);
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, rw::notes_text(repo, job, tasks, learned));
        };
        if !parts.setup.is_empty() {
            self.say("**Getting the code copy ready:**\n\n");
            let t = self.repo_hat(&parts.setup, model, want)?.0;
            self.remember(&mut learned, rw::learned_from(0, "setup", "branch", &t, 800), model, want)?;
            save(&tasks, &learned);
        }
        self.say("\n\n**Planning:**\n\n");
        let plan = self.repo_hat(&rw::plan_task(&parts.brief), model, want)?.0;
        tasks = rw::parse_tasks(&plan);
        if tasks.is_empty() {
            tasks.push(rw::Task { n: 1, kind: "edit".into(), title: "Do the whole job".into(), files: String::new(), state: "to do".into() });
        }
        let before_tasks = plan.split("TASKS").next().unwrap_or("").to_string();
        self.remember(&mut learned, rw::learned_from(0, "plan", "the plan", &before_tasks, 3000), model, want)?;
        save(&tasks, &learned);
        let list: Vec<String> = tasks.iter().map(|t| format!("{}. {}", t.n, t.title)).collect();
        self.driver.event(json!({ "type": "announce", "text": format!("Plan: {} task{}: {}. Notes: {file}", tasks.len(), if tasks.len() == 1 { "" } else { "s" }, list.join(" \u{b7} ")) }));
        // Research first (no helpers here), then the rest in order.
        let order: Vec<usize> = (0..tasks.len()).filter(|&i| tasks[i].kind == "research").chain((0..tasks.len()).filter(|&i| tasks[i].kind != "research")).collect();
        let total = tasks.len();
        for i in order {
            if tasks[i].state == "done" {
                continue;
            }
            tasks[i].state = "in progress".into();
            save(&tasks, &learned);
            let t = tasks[i].clone();
            self.say(&format!("\n\n---\n**Task {} of {total} ({}): {}**\n\n", t.n, t.kind, t.title));
            let brief = rw::task_brief(&parts.brief, &rw::notes_text(repo, job, &tasks, &learned), &t, run_on);
            let (text, notes) = self.repo_hat(&brief, model, want)?;
            tasks[i].state = "done".into();
            let report = if notes.is_empty() { text } else { format!("{text}\n{notes}") };
            self.remember(&mut learned, rw::learned_from(t.n, &t.kind, &t.title, &report, 2500), model, want)?;
            save(&tasks, &learned);
        }
        self.say("\n\n---\n**Wrapping up:**\n\n");
        let wrap = format!("{}\n\n## Where the job stands (your notes)\n{}", parts.wrap_up, rw::notes_text(repo, job, &tasks, &learned));
        let fin = self.repo_hat(&wrap, model, want)?.0;
        self.remember(&mut learned, rw::learned_from(total + 1, "wrap-up", "commit, patch and report", &fin, 2500), model, want)?;
        save(&tasks, &learned);
        Ok(fin)
    }

    /// One coding-hat run of a repository job (runManaged's hat): the job's brain, its long memory, old
    /// tool results cut down. No step limit (Bob capped each task at 40 steps, setup at 10 and the wrap-up at 20; the
    /// do-not-port rules, 21 Dec 2026). Returns what it wrote and what it did.
    fn repo_hat(&mut self, task: &str, model: &str, want: u64) -> Built<(String, String)> {
        self.wear_hat(prompt::Hat::Tinker, task, model, Some(want), HatLimit { max_steps: None, compact: true })
    }

    /// runManaged remember: a line for the notes, shortened by the same brain (no tools) once they grow long.
    fn remember(&mut self, learned: &mut Vec<String>, line: String, model: &str, want: u64) -> Built<()> {
        use super::repo_work as rw;
        learned.push(line);
        if rw::needs_compress(learned, rw::NOTES_MAX) {
            self.driver.event(json!({ "type": "announce", "text": "The notes for this job got long, so they are being shortened to what still matters." }));
            let short = self.wear_hat(prompt::Hat::Tinker, &rw::compress_task(learned), model, Some(want), HatLimit { max_steps: Some(1), compact: true })?.0;
            if !short.is_empty() && js::len16(&short) < js::len16(&learned.join("\n")) {
                *learned = vec![format!("- (Compressed notes) {}", short.trim())];
            }
        }
        Ok(())
    }

    /// brain-hats.js runHat for a specialist hat: the checks before it, its brain (sessions.js modelFor; moot.js
    /// hatBrain from Medium up), then its steps (`wear_hat`).
    fn run_hat(&mut self, ctx: &mut Ctx, hat: &str, task: &str) -> Built<String> {
        let Some(h) = prompt::Hat::from_id(hat) else { return Ok(format!("Error: Unknown hat {hat}.")) };
        // quarantine.js copyHeld: a helper in quarantine isn't sent (brain-hats.js runHat).
        if let Some(held) = self.driver.copy_held(hat) {
            let first = held.split(". ").next().unwrap_or("").to_string();
            self.driver.event(json!({ "type": "announce", "text": format!("{first}.") }));
            return Ok(held);
        }
        let cfg = &self.env.cfg;
        // The research helper only has web tools: with Web search off there's nothing for it to do (web.js WEB_OFF).
        if h == prompt::Hat::Scout && !run_tools::web_on(cfg) {
            return Ok(WEB_OFF.into());
        }
        // Max effort (not on one brain): coding goes research, check, plan, check, do it (moot.js phasedWork).
        if h == prompt::Hat::Tinker && !self.phased && !self.solo && self.effort == Effort::Extreme {
            return self.phased_work(ctx, hat, task);
        }
        let slot = |k: &str| cfg.pointer(&format!("/models/{k}")).and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_string);
        let one = js::truthy(cfg.get("oneBrain")) || self.solo;
        let (model, want) = if self.effort.big() && h != prompt::Hat::Reviewer {
            // hatBrain: coding on the Coding slot, everything else on the big thinker (the main brain here; Deep
            // thinking is a session brain, refused by check_settings).
            match slot("tinker").filter(|_| h == prompt::Hat::Tinker && !one) {
                Some(m) => (m, None),
                None => (self.model()?, None),
            }
        } else {
            let (m, _, c) = crate::status::model_for(cfg, hat);
            if m.is_empty() {
                return unsupported("no brain in the main slot (Node says so in the chat)");
            }
            (m, c.and_then(|c| u64::try_from(c).ok()))
        };
        // A brain this turn already asked with a memory size keeps it (llamacpp.js currentCtx).
        let asked = self.sent.iter().rev().find(|b| b["model"].as_str() == Some(model.as_str())).map(|b| b.get("max_tokens").and_then(Value::as_u64)).unwrap_or(want);
        let (text, notes) = self.wear_hat(h, task, &model, asked, HatLimit::default())?;
        // The return trip (brain-hats.js ctx.hatNotes): the chat learns what the copy did.
        ctx.hat_notes = notes;
        Ok(text)
    }

    /// A copy's run as one named part of a job (moot.js ctx.phase), which its steps think as.
    fn run_hat_in(&mut self, phase: Phase, ctx: &mut Ctx, hat: &str, task: &str) -> Built<String> {
        let was = std::mem::replace(&mut self.hat_phase, phase);
        let out = self.run_hat(ctx, hat, task);
        self.hat_phase = was;
        out
    }

    /// moot.js phasedWork: the coding copy works in three phases, research, plan and do it, and the reviewer checks the
    /// research and the plan before anything changes. Returns what the last phase wrote.
    fn phased_work(&mut self, ctx: &mut Ctx, hat: &str, task: &str) -> Built<String> {
        self.phased = true;
        let rev = hats::reviewer_name(self.env)?;
        self.say("**Research:**\n\n");
        let research = self.run_hat_in(Phase::Research, ctx, hat, &hats::phase_task("research", task, "", ""))?;
        let n1 = self.phase_gate(&rev, "research", &research)?;
        self.say("\n\n---\n**Plan:**\n\n");
        let plan = self.run_hat_in(Phase::Plan, ctx, hat, &hats::phase_task("plan", task, &research, &n1))?;
        let n2 = self.phase_gate(&rev, "plan", &plan)?;
        self.say("\n\n---\n**Doing it:**\n\n");
        self.run_hat_in(Phase::Do, ctx, hat, &hats::phase_task("do", task, &plan, &n2))
    }

    /// phasedWork's gate: the reviewer (on the Review slot brain) checks one phase.
    fn phase_gate(&mut self, rev: &str, phase: &'static str, work: &str) -> Built<String> {
        self.say(&format!("\n\n---\n**{rev}, checking the {phase}:**\n\n"));
        let text = self.reviewer(&hats::gate_task(phase, work), None, false)?;
        self.moot_gates.push(MootRound::Gate(phase, looks_right(&text)));
        Ok(text)
    }

    /// brain-hats.js wearHat: the copy's own system prompt (with the time it is now), the handoff and the job, then its
    /// steps with its own tools. Returns what it wrote; what it did is left in `self.hat_notes`.
    fn wear_hat(&mut self, h: prompt::Hat, task: &str, model: &str, asked: Option<u64>, limit: HatLimit) -> Built<(String, String)> {
        let env = self.env;
        let who = who(&env.cfg);
        let hat = h.id();
        let copy = h.label().to_string();
        let now = self.clock.text()?;
        let mut sys = prompt::with_limits(env, prompt::system_prompt(env, Some(h), &now, Some(&copy), &self.clock.today_if(super::recall::expiry_on(&env.cfg))?), None, Some(h))?;
        if h != prompt::Hat::Reviewer && self.effort.careful() {
            sys.push_str(&format!("\n\n{}", prompt::effort_prompt(self.effort).replace("{{USER}}", &who)));
        }
        let pic_names: Vec<String> = self.pics.iter().map(|r| js::string(r.get("name"))).collect();
        let packet = hats::handoff(env, &self.msgs, &self.text, &pic_names)?;
        // Skills (Lightsmith's own, off by default): the hat's skill goes at the end of its job.
        let skill = crate::skills::job_note(&env.cfg, &env.home, hat);
        let job = if skill.is_empty() { task.to_string() } else { format!("{task}\n\n{skill}") };
        let pic_note = if self.pic_note.is_empty() { String::new() } else { format!("\n\n{}", self.pic_note) };
        let mut user = json!({ "role": "user", "content": format!("{packet}## The job\n{job}{pic_note}") });
        // Raw pictures only go to a brain that can see; any brain still gets the eyes' descriptions above.
        if !self.pics.is_empty() && self.driver.sees(model) {
            user["images"] = json!(self.pics.iter().filter_map(|r| self.driver.pic_base64(r)).collect::<Vec<_>>());
        }
        let mut messages = vec![json!({ "role": "system", "content": sys }), user];
        let tools = tools::hat_tools(env, hat)?;
        self.driver.event(json!({ "type": "hat", "hat": hat, "label": h.label(), "copy": copy }));
        self.driver.hat_start(task);
        let done = self.hat_steps(h, &mut messages, &tools, model, asked, limit);
        self.driver.hat_end(done.is_ok());
        let (text, did) = done?;
        let notes = if did.is_empty() { String::new() } else { format!("[What {copy} ({}) did: {}]", h.label(), did[did.len().saturating_sub(12)..].join(" | ")) };
        Ok((if text.is_empty() { "(No answer.)".into() } else { text }, notes))
    }

    /// wearHat's steps: each reply, its calls mended or sent back, run, and their results handed back, until a reply
    /// with no calls. Returns what the copy wrote and one line per call it made.
    /// `limit.max_steps`: at most that many replies; the last one (after the first) is offered no tools, and its view ends
    /// with the last-step note.
    #[allow(clippy::too_many_arguments)]
    fn hat_steps(&mut self, h: prompt::Hat, messages: &mut Vec<Value>, tools: &[Value], model: &str, asked: Option<u64>, limit: HatLimit) -> Built<(String, Vec<String>)> {
        let who = who(&self.env.cfg);
        let ask = self.text.clone();
        let mut fin = String::new();
        let mut did: Vec<String> = Vec::new();
        let mut bounced = HashMap::new();
        // Bob PR 513 (hat-repeat.js): a helper's steps have no count, so a stuck one is caught as the main chat's are. The
        // same call with nothing changed in between is answered from its first result the second time and ends the
        // helper's work the third time; a changing call that worked (an edit, a command) starts a new round of keys.
        let mut repeats: HashMap<String, (usize, String)> = HashMap::new();
        let (mut version, mut last_change) = (0usize, String::new());
        let mut stuck = false;
        let mut step = 0usize;
        loop {
            let max_steps = limit.max_steps;
            if max_steps.is_some_and(|m| step >= m) {
                break;
            }
            let last_step = max_steps.is_some_and(|m| step + 1 == m);
            // hatView: the last-step note on the last step, else the "where we are" note on a long job (the copy's own
            // turn so far).
            // With the loop helpers off (plainLoop) the copy gets its messages as they are; "last" and "note" switch off
            // their own parts.
            let cfg = &self.env.cfg;
            let note = if loop_help::plain(cfg) {
                String::new()
            } else if last_step {
                if loop_help::off(cfg, "last") { String::new() } else { words::LAST_ROUND_NOTE.replace("{{WHO}}", &who) }
            } else if loop_help::off(cfg, "note") {
                String::new()
            } else {
                prompt::on_track_note(&ask, &messages[1..], step, max_steps, &who)
            };
            let tools: &[Value] = if last_step && step > 0 && !loop_help::off(cfg, "last") { &[] } else { tools };
            let mut view = messages.clone();
            if !note.is_empty() {
                view.push(json!({ "role": "system", "content": note }));
            }
            // The Effort table decides how much each step thinks: the phase this copy works in when there is one (research,
            // plan, do, fix; a reviewer is reviewing all through), else planning until a tool has run.
            let phase = if h == prompt::Hat::Reviewer { Phase::Review } else { self.hat_phase };
            let think = self.step_think(phase, messages.iter().any(|m| m["role"] == "tool"), last_step);
            let loaded_ctx = self.driver.loaded_ctx(model, asked);
            let reply = self.send(&Ask { model, messages: &view, tools, loaded_ctx, think, coding: h == prompt::Hat::Tinker, one_slot: request::one_slot(&self.env.cfg), lc: self.env.cfg.get("llamacpp"), presets: self.env.cfg.get("qwenPresets") }, true)?;
            fin.push_str(reply["content"].as_str().unwrap_or(""));
            messages.push(reply.clone());
            let Some(calls) = calls_of(&reply).cloned() else { break };
            let mut calls = calls;
            let schema = |n: &str| -> Option<Value> { tools::schema_for(self.env, n).ok().flatten().map(|s| s["function"].clone()) };
            mend(&self.env.cfg, &mut calls, &schema, &mut bounced)?;
            let offered: Vec<&str> = tools.iter().filter_map(|t| t.pointer("/function/name").and_then(Value::as_str)).collect();
            for c in calls.iter_mut() {
                let name = c.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
                if c.get("bounce").is_none() && !name.is_empty() && !offered.contains(&name.as_str()) && tools::raw_schema(&name).is_some() && !run_tools::is_look(&name) {
                    c["bounce"] = json!(format!("(Not run: {name} isn't one of the tools for this job.)"));
                }
            }
            let last = messages.len() - 1;
            messages[last]["tool_calls"] = Value::Array(calls.clone());
            self.driver.together(&calls)?;
            for call in &calls {
                if self.driver.stopped() {
                    return unsupported("Stopped.");
                }
                let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
                let (text, ok) = match call.get("bounce").and_then(Value::as_str) {
                    Some(b) => (b.to_string(), Some(false)),
                    None => {
                        let args = call.pointer("/function/arguments").cloned().unwrap_or(Value::Null);
                        let k = guards::call_key(&name, &args);
                        let key = format!("{version}|{k}");
                        let said = repeat_check(&mut repeats, &key);
                        if said == "stop" {
                            stuck = true;
                        }
                        if said != "new" {
                            (guards::repeat_note(&repeats.get(&key).map(|e| e.1.clone()).unwrap_or_default()), None)
                        } else {
                            let r = self.driver.tool(call, &self.msgs)?;
                            if let Some(e) = repeats.get_mut(&key) {
                                e.1 = r.text.clone();
                            }
                            if !run_tools::is_look(&name) && !r.text.starts_with("Error:") && k != last_change {
                                version += 1;
                                last_change = k;
                            }
                            let mut t = r.text.clone();
                            if !r.whole && !r.hinted && t.starts_with("Error:") && !loop_help::off(&self.env.cfg, "hint") {
                                t.push_str(&guards::error_hint(&name, &t));
                            }
                            (t, r.ok)
                        }
                    }
                };
                messages.push(tool_message(call, &text, ok));
                let a = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
                let where_ = ["path", "url", "query", "name"].iter().find_map(|k| a.get(*k).filter(|v| js::truthy(Some(v)))).map(|v| js::string(Some(v))).unwrap_or_default();
                let flat = one_line(&text);
                did.push(format!("{name}{}: {}", if where_.is_empty() { String::new() } else { format!(" {}", js::slice(&where_, 160)) }, js::slice(&flat, 240)));
            }
            // A repository job on a long memory: older tool results are cut down before it overflows
            // (self-work-plan.js compactMessages).
            if limit.compact {
                super::repo_work::compact_messages(messages, super::repo_work::chars_for(asked.unwrap_or(32768)));
            }
            self.driver.event(json!({ "type": "token", "text": "\n\n" }));
            if stuck {
                self.driver.event(json!({ "type": "announce", "text": HAT_REPEAT_STOP }));
                fin.push_str(&format!("\n\n{HAT_REPEAT_STOP}"));
                break;
            }
            step += 1;
            if limit.max_steps.is_some_and(|m| step >= m) {
                break;
            }
        }
        Ok((fin, did))
    }

    /// step-thinking.js stepThink and solo-effort.js soloThink: the level the Effort table gives this step. A step whose
    /// phase nobody named is the answer on the last round, doing once a tool has run, else planning. With "Think to plan
    /// and review, not on each step" off, the doing steps and the answer think as hard as the plan (not with Effort on one
    /// brain, which always follows the table).
    fn step_think(&self, phase: Phase, doing: bool, last_round: bool) -> Think {
        let at = match phase {
            Phase::None if last_round => Phase::Answer,
            Phase::None if doing => Phase::Do,
            Phase::None => Phase::Plan,
            p => p,
        };
        let at = if !self.solo && !step_thinking_on(&self.env.cfg) && matches!(at, Phase::Do | Phase::Answer) { Phase::Plan } else { at };
        effort_think(self.effort, at)
    }

    /// brain-hats.js wearHat for the reviewer copy: its own system prompt (with the time it is now), the handoff and
    /// the job, then its steps. Returns what it wrote.
    fn reviewer(&mut self, task: &str, max_steps: Option<usize>, no_tools: bool) -> Built<String> {
        let env = self.env;
        let model = match review_model(&env.cfg) {
            Some(m) => m,
            None => self.model()?,
        };
        let copy = hats::reviewer_name(env)?;
        let now = self.clock.text()?;
        let sys = prompt::with_limits(env, prompt::system_prompt(env, Some(prompt::Hat::Reviewer), &now, Some(&copy), &self.clock.today_if(super::recall::expiry_on(&env.cfg))?), None, Some(prompt::Hat::Reviewer))?;
        let pic_names: Vec<String> = self.pics.iter().map(|r| js::string(r.get("name"))).collect();
        let packet = hats::handoff(env, &self.msgs, &self.text, &pic_names)?;
        // Skills (Lightsmith's own, off by default): the reviewer's skill goes at the end of its job.
        let skill = crate::skills::job_note(&env.cfg, &env.home, "reviewer");
        let job = if skill.is_empty() { task.to_string() } else { format!("{task}\n\n{skill}") };
        let pic_note = if self.pic_note.is_empty() { String::new() } else { format!("\n\n{}", self.pic_note) };
        let mut user = json!({ "role": "user", "content": format!("{packet}## The job\n{job}{pic_note}") });
        // Raw pictures only go to a brain that can see; any brain still gets the eyes' descriptions above.
        if !self.pics.is_empty() && self.driver.sees(&model) {
            user["images"] = json!(self.pics.iter().filter_map(|r| self.driver.pic_base64(r)).collect::<Vec<_>>());
        }
        let mut messages = vec![json!({ "role": "system", "content": sys }), user];
        let tools = if no_tools { Vec::new() } else { tools::reviewer_tools(env, self.solo)? };
        // brain-hats.js runHat: the copy's line in the chat, quiet when the review brain still has to load (its load
        // line says it all, live.rs review_load_line).
        let quiet = !self.driver.holds(&model);
        let mut hat = json!({ "type": "hat", "hat": "reviewer", "label": "Review", "copy": copy });
        if quiet {
            hat["quiet"] = json!(true);
        }
        self.driver.event(hat);
        self.driver.hat_start(task);
        // wearHat's steps: a review may look things up with its tools before it gives its verdict.
        let done = self.hat_steps(prompt::Hat::Reviewer, &mut messages, &tools, &model, None, HatLimit { max_steps, compact: false });
        self.driver.hat_end(done.is_ok());
        let (said, _) = done?;
        Ok(if said.is_empty() { "(No answer.)".into() } else { said })
    }

    /// moot.js runMoot at High and Extreme with Effort on one brain off: the draft, then the reviewer's check.
    /// moot.js runMoot. `quick`: the Low and Medium quick look by a paired machine ("Review by my other Bobs").
    fn moot(&mut self, base: usize, quick: bool) -> Built<()> {
        let added = &self.msgs[base..];
        let Some(draft) = added.iter().rev().find(|m| m["role"] == "assistant" && m.get("tool_calls").is_none() && m["content"].as_str().is_some_and(|s| !s.is_empty())) else { return Ok(()) };
        let draft = draft["content"].as_str().unwrap_or("").to_string();
        let used: Vec<String> = added.iter().filter_map(calls_of).flatten().filter_map(|c| c.pointer("/function/name").and_then(Value::as_str).map(str::to_string)).collect();
        if used.iter().any(|n| ["make_image", "make_video", "make_music", "make_sound", "workshop_run"].contains(&n.as_str())) {
            return Ok(());
        }
        if js_len(&draft) < 200 && used.is_empty() {
            if quick {
                return Ok(()); // a quick look skips short chit-chat without a word
            }
            self.driver.event(json!({ "type": "announce", "text": "Short reply, so the second look was skipped." }));
            return Ok(());
        }
        let rev = hats::reviewer_name(self.env)?;
        if non_answer(&draft, &used) {
            // Nothing to check: said plainly instead of approving it.
            let end = format!("**Second look done:** the answer came out as a tool step ({}), not an answer, so there was nothing to check. Result: not finished. Ask me again.", js::slice(js::trim(&draft), 80));
            self.driver.event(json!({ "type": "token", "text": format!("\n\n{end}") }));
            self.msgs.push(json!({ "role": "assistant", "content": end, "moot": "minutes" }));
            return Ok(());
        }
        if quick {
            // brain-hats.js quickReviewer: a paired machine gives it, only with "Borrow a brain" on and a machine paired
            // (which the Rust brain doesn't lend yet; check_settings refuses that switch). None here: no check.
            return Ok(());
        }
        let tool_text: String = added.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap_or("")).collect::<Vec<_>>().join("\n");
        // Code was changed this turn: a workbench note "edit_file <path>: <result>" that isn't an error, or an edit of
        // the main turn's own.
        let changed_code = jsre::test(r"\b(?:edit_file|write_file)\b[^|\]]*?:\s*(?!Error|.*said no)", "", &tool_text)
            || added.iter().any(|m| m["role"] == "tool" && matches!(m["tool_name"].as_str(), Some("edit_file" | "write_file")) && !jsre::test(r"^Error|said no", "i", m["content"].as_str().unwrap_or("")));
        let _ = rev;
        // The checks of a coding job's research and plan come first (ctx.mootRounds, as they were when the moot began).
        let mut rounds: Vec<MootRound> = self.moot_gates.clone();
        let mut res = self.moot_check(1, &draft, &tool_text, &mut rounds)?;
        // done-loop.js doneLoop (Dec 14 and 15): code changed this turn is reviewed, fixed and tested until the review says
        // it's right, the model judges another round wouldn't help, or it's stuck. No round count, at High and Max alike.
        let (mut prints, mut found): (Vec<done_loop::Print>, Vec<String>) = (Vec::new(), Vec::new());
        let (mut tactic_at, mut n, mut last_fix, mut last_did) = (None::<usize>, 1usize, String::new(), String::new());
        while !res.0 && !res.1 && changed_code && !self.held && !self.driver.stopped() {
            let text = res.2.clone();
            prints.push(done_loop::round_print(&text, std::slice::from_ref(&last_fix), std::slice::from_ref(&last_did)));
            let step = done_loop::stuck_step(&prints, tactic_at);
            if step == done_loop::Step::Stuck {
                let line = done_loop::stuck_line(&text);
                self.say(&format!("\n\n{line}"));
                self.msgs.push(json!({ "role": "assistant", "content": line, "moot": "check" }));
                rounds.push(MootRound::Stuck);
                break;
            }
            let tactic = step == done_loop::Step::Tactic;
            if n > 1 && !tactic {
                // Its own call on another round: no tools, one step.
                let call = self.reviewer(&done_loop::judge_task(&found, &text), Some(1), true)?;
                if self.driver.stopped() {
                    break;
                }
                if !done_loop::judge_says_go(&call) {
                    let line = done_loop::settled_line(&call, &text);
                    self.say(&format!("\n\n{line}"));
                    self.msgs.push(json!({ "role": "assistant", "content": line, "moot": "check" }));
                    rounds.push(MootRound::Settled);
                    break;
                }
            }
            found.push(text.clone());
            if tactic {
                tactic_at = Some(prints.len() - 1);
            } else if tactic_at.is_some_and(|t| prints.len() - 1 > t) {
                // Real progress after a change of tactic resets it.
                tactic_at = None;
            }
            let copy = prompt::Hat::Tinker.label();
            self.say(&format!("\n\n---\n**{copy}, fixing{}:**\n\n", if tactic { ", a different way" } else { "" }));
            let lead = if tactic { format!("{}\n\n", done_loop::TACTIC_NOTE) } else { String::new() };
            let mut ctx = Ctx::new(&self.text, false, false);
            last_fix = self.run_hat_in(Phase::Fix, &mut ctx, "tinker", &format!("{lead}{}", hats::fix_task(&text)))?;
            last_did = std::mem::take(&mut ctx.hat_notes);
            self.msgs.push(json!({ "role": "assistant", "content": last_fix, "moot": "fix" }));
            rounds.push(MootRound::Fixed(copy));
            if self.driver.stopped() {
                break;
            }
            n += 1;
            res = self.moot_check(n, &draft, &tool_text, &mut rounds)?;
        }
        let minutes = moot_minutes_of(&rounds);
        self.driver.event(json!({ "type": "token", "text": format!("\n\n{minutes}") }));
        self.msgs.push(json!({ "role": "assistant", "content": minutes, "moot": "minutes" }));
        Ok(())
    }

    /// moot.js runMoot's check: the heading, the review, what became of a corrected answer, and its round. Returns
    /// (looks right, off topic, the review's words).
    fn moot_check(&mut self, n: usize, draft: &str, tool_text: &str, rounds: &mut Vec<MootRound>) -> Built<(bool, bool, String)> {
        let who = who(&self.env.cfg);
        self.say(&format!("\n\n---\n**Second look{}:**\n\n", if n > 1 { " (again)" } else { "" }));
        let quarantine = super::quarantine::on(&self.env.cfg);
        let text = self.reviewer(&hats::check_task(&self.text, &who, quarantine), None, false)?;
        self.msgs.push(json!({ "role": "assistant", "content": format!("Second look: {text}"), "moot": "check" }));
        // Quarantine on: the review may say the assistant went off track; quarantined, there are no fix rounds.
        if quarantine && self.driver.review_flag(&text)? {
            self.held = true;
        }
        // moot.js: a corrected answer about something other than the question, or one that adds nothing, is set aside
        // and the first answer stays (two-Bob trials A and C).
        let corrected = jsre::test(r"corrected answer:", "i", &text);
        let off_topic = corrected && off_topic_fix(&self.text, draft, &text);
        if off_topic {
            self.say("\n\n_That corrected answer is about something other than what was asked, so the first answer stays._");
        }
        let weak = if corrected && !off_topic { weak_fix(draft, &text, tool_text) } else { None };
        if let Some(w) = weak {
            self.say(&format!("\n\n_{}, so the first answer stays and the points above are a note._", if w == Weak::Copy { "That corrected answer is nearly the same as the first answer" } else { "That corrected answer adds nothing from what was looked up" }));
        }
        let fix = Fix { off_topic, weak, corrected: corrected && !off_topic && weak.is_none() };
        rounds.push(MootRound::Checked(verdict_of(&text, fix), fix));
        Ok((looks_right(&text) && !off_topic, off_topic, text))
    }

    /// The last thing Bob said since `from`, as the chat shows it.
    fn last_said(&self, from: usize) -> String {
        self.msgs[from..].iter().rev().find(|m| m["role"] == "assistant" && calls_of(m).is_none() && m.get("moot").is_none() && m["content"].as_str().is_some_and(|s| !s.trim().is_empty())).and_then(|m| m["content"].as_str()).unwrap_or("").to_string()
    }

    /// A token on the events stream (soloRun say).
    fn say(&mut self, text: &str) {
        self.driver.event(json!({ "type": "token", "text": text }));
    }

    /// One of his own reviews (soloRun check): its heading, the review, and its round.
    fn self_review(&mut self, s: &mut Solo) -> Built<String> {
        s.checks += 1;
        let n = s.checks;
        self.say(&format!("\n\n---\n**Checking my own work{}:**\n\n", if n > 1 { " (again)" } else { "" }));
        s.reviews += 1;
        let who = who(&self.env.cfg);
        let task = hats::review_task(&self.text, &who, true, &hats::solo_ledger(&self.msgs, s.start), s.max, self.facts.is_some());
        let text = self.reviewer(&task, Some(REVIEW_STEPS), false)?;
        self.msgs.push(json!({ "role": "assistant", "content": format!("My own review: {text}"), "moot": "check" }));
        s.rounds.push(Round::Check { n, ok: looks_right(&text) });
        Ok(text)
    }

    /// soloRun go: one part of the job, with no step count (Bob #501: SOLO_CALLS is gone), and no tools once the repeat
    /// guard stopped one.
    fn go(&mut self, note: &str, phase: Phase, s: &mut Solo) -> Built<bool> {
        let stop = self.run_on(note, phase, s.blocked, None)?;
        if stop {
            s.blocked = true;
        }
        Ok(stop)
    }

    /// soloRun improve: one round to improve the reply after a review (a different way when the last round changed
    /// nothing).
    fn improve(&mut self, text: &str, tactic: bool, s: &mut Solo) -> Built<()> {
        self.say(&format!("\n\n---\n**Improving it{}:**\n\n", if tactic { ", a different way" } else { "" }));
        let from = self.msgs.len();
        s.fix_from = from;
        let lead = if tactic { format!("{}\n\n", done_loop::TACTIC_NOTE) } else { String::new() };
        let note = format!("{lead}{}", hats::improve_note(text, true, &hats::solo_ledger(&self.msgs, s.start)));
        self.go(&note, Phase::Fix, s)?;
        s.rounds.push(Round::Improve { unhappy: not_happy(&self.last_said(from)) });
        Ok(())
    }

    /// Max's plan check (soloRun's plan gate): its heading, the check (no tools, one step) and its round.
    fn plan_check(&mut self, s: &mut Solo) -> Built<String> {
        self.say(&format!("\n\n---\n**Checking the plan{}:**\n\n", if s.gates > 0 { " (again)" } else { "" }));
        s.reviews += 1;
        s.gates += 1;
        let text = self.reviewer(&hats::plan_gate_task(&s.plan), Some(1), true)?;
        self.msgs.push(json!({ "role": "assistant", "content": format!("My own plan check: {text}"), "moot": "check" }));
        s.rounds.push(Round::Gate { ok: looks_right(&text) });
        Ok(text)
    }

    /// Max's plan improved after its check (a different way when the last round changed nothing).
    fn replan(&mut self, text: &str, tactic: bool, s: &mut Solo) -> Built<()> {
        self.say(&format!("\n\n---\n**Improving the plan{}:**\n\n", if tactic { ", a different way" } else { "" }));
        let from = self.msgs.len();
        s.plan_from = from;
        let lead = if tactic { format!("{}\n\n", done_loop::TACTIC_NOTE) } else { String::new() };
        self.run_on(&format!("{lead}{}", hats::replan_note(text)), Phase::Plan, false, None)?;
        let better = self.last_said(from);
        if !hats::plan_steps(&better).is_empty() {
            s.plan = better;
        }
        Ok(())
    }

    /// done-loop.js doneLoop: review, fix, review again until the review says "Looks right.", the model judges another
    /// round wouldn't help (from the second round on), a round comes back exactly as an earlier one even after a change of
    /// tactic, or Stop. No round count.
    fn done_loop(&mut self, plan: bool, s: &mut Solo) -> Built<LoopEnd> {
        let (mut prints, mut found): (Vec<done_loop::Print>, Vec<String>) = (Vec::new(), Vec::new());
        let (mut tactic_at, mut rounds) = (None::<usize>, 0usize);
        loop {
            if self.driver.stopped() {
                return Ok(LoopEnd::Stopped);
            }
            let text = if plan { self.plan_check(s)? } else { self.self_review(s)? };
            if looks_right(&text) {
                return Ok(LoopEnd::Done);
            }
            if self.driver.stopped() {
                return Ok(LoopEnd::Stopped);
            }
            let (work, tests) = if plan { done_loop::round_work(&self.msgs, s.plan_from, &s.plan.clone()) } else { done_loop::round_work(&self.msgs, s.fix_from, &self.last_said(s.start)) };
            prints.push(done_loop::round_print(&text, &work, &tests));
            let step = done_loop::stuck_step(&prints, tactic_at);
            if step == done_loop::Step::Stuck {
                self.say(&format!("\n\n{}", done_loop::stuck_line(&text)));
                return Ok(LoopEnd::Stuck(text));
            }
            if rounds > 0 && step != done_loop::Step::Tactic {
                // His own call on another round (Bob, Dec 15): no tools, one step.
                s.reviews += 1;
                let call = self.reviewer(&done_loop::judge_task(&found, &text), Some(1), true)?;
                if self.driver.stopped() {
                    return Ok(LoopEnd::Stopped);
                }
                if !done_loop::judge_says_go(&call) {
                    self.say(&format!("\n\n{}", done_loop::settled_line(&call, &text)));
                    return Ok(LoopEnd::Settled(call, text));
                }
            }
            found.push(text.clone());
            if step == done_loop::Step::Tactic {
                tactic_at = Some(prints.len() - 1);
            } else if tactic_at.is_some_and(|t| prints.len() - 1 > t) {
                // Real progress after a change of tactic resets it.
                tactic_at = None;
            }
            rounds += 1;
            let tactic = step == done_loop::Step::Tactic;
            if plan {
                self.replan(&text, tactic, s)?;
            } else {
                self.improve(&text, tactic, s)?;
            }
        }
    }

    /// soloRun untilDone: the answer reviewed and improved until it's done; a stuck or settled end is kept in the chat.
    fn until_done(&mut self, s: &mut Solo) -> Built<()> {
        match self.done_loop(false, s)? {
            LoopEnd::Stuck(last) => {
                s.rounds.push(Round::Stuck);
                self.msgs.push(json!({ "role": "assistant", "content": done_loop::stuck_line(&last), "moot": "check" }));
            }
            LoopEnd::Settled(why, last) => {
                s.rounds.push(Round::Settled);
                self.msgs.push(json!({ "role": "assistant", "content": done_loop::settled_line(&why, &last), "moot": "check" }));
            }
            LoopEnd::Done | LoopEnd::Stopped => {}
        }
        Ok(())
    }

    /// soloRun finish: the shown reply (the job's last reply since `start`) must hold the result. One more go if it
    /// doesn't (ANSWER_AGAIN), then the last full version since `from`, or else the jobs' own reports.
    fn solo_finish(&mut self, from: usize, s: &mut Solo) -> Built<()> {
        let start = s.start;
        let last = |msgs: &[Value]| msgs[start.min(msgs.len())..].iter().rposition(|m| m["role"] == "assistant" && calls_of(m).is_none() && m.get("moot").is_none()).map(|i| i + start);
        let weak_at = |msgs: &[Value], i: usize| hats::weak_answer(msgs[i]["content"].as_str().unwrap_or(""));
        if self.driver.stopped() || last(&self.msgs).is_some_and(|i| !weak_at(&self.msgs, i)) {
            return Ok(());
        }
        self.say("\n\n---\n");
        let did = hats::done_note(&hats::solo_ledger(&self.msgs, start));
        self.run_on(&format!("{}{did}", words::ANSWER_AGAIN), Phase::Answer, true, None)?;
        let end = last(&self.msgs);
        if self.driver.stopped() || end.is_some_and(|i| !weak_at(&self.msgs, i)) {
            return Ok(());
        }
        let good = self.msgs[from.min(self.msgs.len())..]
            .iter()
            .filter(|m| m["role"] == "assistant" && calls_of(m).is_none() && m.get("moot").is_none())
            .filter_map(|m| m["content"].as_str())
            .filter(|t| !t.trim().is_empty() && !hats::weak_answer(t))
            .last()
            .map(str::to_string);
        // The reports as they are, in the jobs' own words, with no heading about jobs.
        let text = good.clone().unwrap_or_else(|| s.reports.iter().filter(|t| !hats::weak_answer(t)).cloned().collect::<Vec<_>>().join("\n\n"));
        if text.is_empty() {
            return Ok(());
        }
        match end {
            Some(i) => self.msgs[i]["content"] = json!(text),
            None => self.msgs.push(json!({ "role": "assistant", "content": text })),
        }
        self.say(&format!("\n\n{text}"));
        s.rounds.push(Round::Fallback { reports: good.is_none() });
        Ok(())
    }

    /// soloRun's end: the minutes, said and kept.
    fn solo_minutes(&mut self, max: bool, rounds: &[Round]) {
        if self.driver.stopped() {
            return;
        }
        let minutes = solo_minutes(max, rounds);
        self.say(&format!("\n\n{minutes}"));
        self.msgs.push(json!({ "role": "assistant", "content": minutes, "moot": "minutes" }));
    }

    /// Effort on one brain at High: the job, then his own review and improving until it's done.
    fn solo_high(&mut self) -> Built<()> {
        let mut s = Solo::new(self.msgs.len(), false);
        self.run_on("", Phase::None, false, None)?;
        if self.driver.stopped() || self.last_said(s.start).is_empty() {
            return Ok(());
        }
        s.fix_from = self.msgs.len();
        self.until_done(&mut s)?;
        self.solo_finish(s.start, &mut s)?;
        self.solo_minutes(false, &s.rounds);
        Ok(())
    }

    /// Effort on one brain at Max: a plan (looking only), its check until it's right, each step as its own job, the
    /// answer, and its review until it's done.
    fn solo_max(&mut self) -> Built<()> {
        let mut s = Solo::new(self.msgs.len(), true);
        self.say("**Plan:**\n\n");
        let mut from = self.msgs.len();
        self.run_on(&plan_note(), Phase::Plan, false, None)?;
        s.plan = self.last_said(from);
        if !self.driver.stopped() && hats::plan_steps(&s.plan).is_empty() {
            self.say("\n\n_That isn't a step-by-step plan yet. Planning again:_\n\n");
            from = self.msgs.len();
            self.run_on(&plan_again(), Phase::Plan, false, None)?;
            let again = self.last_said(from);
            if !hats::plan_steps(&again).is_empty() {
                s.plan = again;
            }
        }
        let mut list = hats::plan_steps(&s.plan);
        if self.driver.stopped() {
            return Ok(());
        }
        if list.is_empty() {
            // No plan came: the tries leave the chat (they were the answer in disguise), the repeat guard and the turn's
            // record forget them too, and the ask runs as one job.
            let keep = self.msgs.iter().rposition(|m| m["role"] == "user").map_or(0, |i| i + 1);
            self.msgs.truncate(keep);
            self.solo_seen.clear();
            self.solo_actions.clear();
            self.say("\n\n_No step-by-step plan came out, so I'm doing this as one job and checking it twice._\n\n");
            s.rounds.push(Round::NoPlan);
            self.go(words::DIRECT_NOTE, Phase::Do, &mut s)?;
            let said = self.last_said(s.start);
            if !said.is_empty() {
                s.reports.push(said);
            }
        } else {
            // A one-step plan is the ask itself: no check of how it splits. A longer one is checked and improved until
            // the check says it's right (or it's stuck, or settled).
            if list.len() > 1 {
                s.plan_from = self.msgs.len();
                if matches!(self.done_loop(true, &mut s)?, LoopEnd::Stuck(_) | LoopEnd::Settled(..)) {
                    s.rounds.push(Round::Gate { ok: false });
                    self.say("\n\n_Going ahead with the plan as it stands; the open points are above._");
                }
            }
            list = hats::plan_steps(&s.plan);
            // "Plan before big jobs" on: the checked plan goes on the plan card, and nothing starts before Go ahead. The
            // jobs after it don't ask for another plan (the driver keeps the plan as shown).
            if is_true(&self.env.cfg, "/planFirst") && !self.driver.stopped() {
                let mut answer = PlanPick::No;
                for n in 1..=3 {
                    if self.driver.stopped() {
                        break;
                    }
                    answer = self.driver.solo_plan_card(&list)?;
                    s.rounds.push(Round::Card { ok: answer == PlanPick::Go });
                    let PlanPick::Change(note) = &answer else { break };
                    if n == 3 {
                        break;
                    }
                    let note = note.clone();
                    self.say("\n\n---\n**Changing the plan:**\n\n");
                    from = self.msgs.len();
                    self.run_on(&hats::user_change_note(&note, &who(&self.env.cfg)), Phase::Plan, false, None)?;
                    let changed = self.last_said(from);
                    if !hats::plan_steps(&changed).is_empty() {
                        s.plan = changed;
                        list = hats::plan_steps(&s.plan);
                    }
                }
                if answer != PlanPick::Go {
                    if !self.driver.stopped() {
                        let t = "Okay, I haven't started any of it. What would you like instead?";
                        self.say(&format!("\n\n{t}"));
                        self.msgs.push(json!({ "role": "assistant", "content": t }));
                    }
                    return Ok(());
                }
            }
            let plan = s.plan.clone();
            for (i, step) in list.iter().enumerate() {
                if self.driver.stopped() {
                    break;
                }
                self.say(&format!("\n\n---\n**Job {} of {}:** {step}\n\n", i + 1, list.len()));
                let before = self.msgs.len();
                let stop = self.go(&hats::step_note(i + 1, list.len(), step, &plan), Phase::Do, &mut s)?;
                let said = self.last_said(before);
                if !said.is_empty() {
                    s.reports.push(said);
                }
                s.rounds.push(Round::Step);
                if stop && i < list.len() - 1 {
                    self.say(&format!("\n\n_The same call kept coming back, so I stopped before job {}._", i + 2));
                    s.rounds.push(Round::Stopped { at: i + 2 });
                    break;
                }
            }
        }
        if !self.driver.stopped() {
            self.say("\n\n---\n");
            let answer_from = self.msgs.len();
            let did = hats::done_note(&hats::solo_ledger(&self.msgs, s.start));
            self.run_on(&format!("{}{did}", words::ANSWER_NOTE), Phase::Answer, true, None)?;
            if !self.driver.stopped() && hats::weak_answer(&self.last_said(answer_from)) {
                let did = hats::done_note(&hats::solo_ledger(&self.msgs, s.start));
                self.run_on(&format!("{}{did}", words::ANSWER_AGAIN), Phase::Answer, true, None)?;
            }
            s.fix_from = self.msgs.len();
            self.until_done(&mut s)?;
            self.solo_finish(answer_from, &mut s)?;
        }
        self.solo_minutes(true, &s.rounds);
        Ok(())
    }
}

/// A High or Max job on one brain as it goes (soloRun's own variables).
struct Solo {
    /// Where the job's messages begin.
    start: usize,
    /// Max (its reviews ask how to make it better).
    max: bool,
    reviews: usize,
    /// A part hit the repeat guard: the parts after it get no tools.
    blocked: bool,
    rounds: Vec<Round>,
    /// What each Max job said at its end, in case the answer doesn't hold the result.
    reports: Vec<String>,
    plan: String,
    /// Where the last fix round, and the last plan improvement, began (their calls and results are that round's work).
    fix_from: usize,
    plan_from: usize,
    checks: usize,
    gates: usize,
}

impl Solo {
    fn new(start: usize, max: bool) -> Self {
        Solo { start, max, reviews: 0, blocked: false, rounds: Vec::new(), reports: Vec::new(), plan: String::new(), fix_from: start, plan_from: start, checks: 0, gates: 0 }
    }
}

/// How a review-and-fix loop ended (done-loop.js doneLoop's end), with the last review and the model's reason.
enum LoopEnd {
    Done,
    Stopped,
    Stuck(String),
    Settled(String, String),
}

/// solo-effort.js PLAN_NOTE as Bob says it since #501: as many small jobs as the ask needs (no cap of 6).
fn plan_note() -> String {
    words::PLAN_NOTE.replace(super::house::PLAN_NOTE_CAP.0, super::house::PLAN_NOTE_CAP.1)
}

/// solo-effort.js PLAN_AGAIN without the cap of 6.
fn plan_again() -> String {
    words::PLAN_AGAIN.replace(super::house::PLAN_AGAIN_CAP.0, super::house::PLAN_AGAIN_CAP.1)
}

/// What happened in a High or Max job on one brain, for its minutes (soloRun rounds).
#[derive(Debug, Clone)]
enum Round {
    Gate { ok: bool },
    Step,
    Stopped { at: usize },
    Check { n: usize, ok: bool },
    Improve { unhappy: String },
    /// No step-by-step plan came, so the ask ran as one job.
    NoPlan,
    /// The plan card's answer ("Plan before big jobs"): Go ahead or not.
    Card { ok: bool },
    /// The answer left the result out twice: the last full version stands in, or the jobs' own reports.
    Fallback { reports: bool },
    /// The review loop stopped stuck (done-loop.js): a round came back the same even after a change of tactic.
    Stuck,
    /// The review loop stopped on the model's own judgement that another round wouldn't help.
    Settled,
}

/// solo-effort.js soloMinutes.
fn solo_minutes(max: bool, rounds: &[Round]) -> String {
    let mut words: Vec<String> = Vec::new();
    let gates: Vec<bool> = rounds.iter().filter_map(|r| if let Round::Gate { ok } = r { Some(*ok) } else { None }).collect();
    if let Some(last) = gates.last() {
        words.push(format!("plan checked {}{}", if gates.len() == 1 { "once".to_string() } else { format!("{} times", gates.len()) }, if *last { "" } else { ", points still open" }));
    }
    let jobs = rounds.iter().filter(|r| matches!(r, Round::Step)).count();
    if jobs > 0 {
        words.push(format!("{jobs} {}", if jobs == 1 { "job" } else { "jobs" }) + " done");
    }
    if let Some(Round::Stopped { at }) = rounds.iter().find(|r| matches!(r, Round::Stopped { .. })) {
        words.push(format!("stopped before job {at}: the same call kept coming back"));
    }
    for r in rounds {
        match r {
            Round::Check { n, ok } => words.push(format!("review {n}: {}", if *ok { "looks right" } else { "improve it" })),
            Round::Improve { .. } => words.push("improved it".into()),
            _ => {}
        }
    }
    if rounds.iter().any(|r| matches!(r, Round::NoPlan)) {
        words.push("no step-by-step plan came, so one job".into());
    }
    if rounds.iter().any(|r| matches!(r, Round::Card { ok: true })) {
        words.push("you said go ahead to the plan".into());
    }
    if let Some(Round::Fallback { reports }) = rounds.iter().find(|r| matches!(r, Round::Fallback { .. })) {
        words.push(if *reports { "the answer is the jobs' own reports (the written answer left the result out)" } else { "the answer is my last full version (the rewrite left the result out)" }.into());
    }
    let last_check = rounds.iter().rev().find_map(|r| if let Round::Check { ok, .. } = r { Some(*ok) } else { None });
    let unhappy = rounds.iter().rev().find_map(|r| if let Round::Improve { unhappy } = r { Some(unhappy.as_str()).filter(|u| !u.is_empty()) } else { None }).unwrap_or("");
    let not_happy = if unhappy.is_empty() { String::new() } else { format!(" Not happy with: {unhappy}") };
    let ends_on_improve = matches!(rounds.iter().rfind(|r| !matches!(r, Round::Fallback { .. })), Some(Round::Improve { .. }));
    let end = if rounds.iter().any(|r| matches!(r, Round::Settled)) {
        format!("Result: improved until another round wouldn't help; the small points left are above.{not_happy}")
    } else if rounds.iter().any(|r| matches!(r, Round::Stuck)) {
        format!("Result: stuck, not finished (the open points are above).{not_happy}")
    } else if last_check == Some(true) && !ends_on_improve {
        "Result: checked, nothing open.".to_string()
    } else if last_check.is_some() {
        format!("Result: stopped before the last check.{not_happy}")
    } else {
        String::new()
    };
    let words = if words.is_empty() { "nothing to check".to_string() } else { words.join(" · ") };
    js::trim(&format!("**{}:** {words}. {end}", if max { "Max effort" } else { "High effort" })).to_string()
}

/// solo-effort.js notHappy: what the reply says it is not happy with, at most 600 characters.
fn not_happy(text: &str) -> String {
    match jsre::first(r"not happy with:\s*([\s\S]*)$", "i", text) {
        Some(c) => js::slice(js::trim(c.get(1).and_then(|g| g.as_ref()).map(|g| g.1.as_str()).unwrap_or("")), 600),
        None => String::new(),
    }
}

/// moot.js mootMinutes for the one check this port makes (no fix round, no corrected answer).
/// What became of a reviewer's corrected answer (moot.js check's round: offTopic, weak, corrected).
#[derive(Default, Clone, Copy)]
struct Fix {
    off_topic: bool,
    weak: Option<Weak>,
    corrected: bool,
}

/// moot.js weakFix's two kinds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Weak {
    /// Nearly the same words as the first answer.
    Copy,
    /// New things that nothing looked up this turn says.
    Ungrounded,
}

const TOPIC_STOP: &[&str] = &[
    "about", "after", "again", "also", "been", "could", "does", "doing", "done", "each", "from", "have", "here", "into", "just", "like", "make", "more", "most", "much", "only", "other", "over", "said", "same", "should", "some",
    "such", "than", "that", "them", "then", "there", "these", "they", "this", "those", "very", "what", "when", "where", "which", "while", "will", "with", "would", "your", "yours", "bob's", "hey", "thanks", "please", "tell",
    "show", "give", "want", "need", "know", "think",
];

/// moot.js topicWords.
fn topic_words(t: &str) -> std::collections::BTreeSet<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"[a-z0-9][a-z0-9'-]{3,}").expect("topic words"));
    re.find_iter(&t.to_lowercase()).map(|m| m.as_str().to_string()).filter(|w| !TOPIC_STOP.contains(&w.as_str())).collect()
}

/// moot.js correctedPart: what follows "Corrected answer:".
fn corrected_part(text: &str) -> String {
    jsre::first(r"corrected answer:\s*([\s\S]*)$", "i", text).and_then(|c| c.get(1).cloned().flatten()).map(|(_, t)| t).unwrap_or_default()
}

/// moot.js offTopicFix: the corrected answer shares no words with the question, while the first answer does.
fn off_topic_fix(question: &str, draft: &str, review: &str) -> bool {
    let words = topic_words(question);
    if words.is_empty() {
        return false;
    }
    let hits = |t: &str| {
        let have = topic_words(t);
        words.iter().filter(|w| have.contains(*w)).count()
    };
    let fix = corrected_part(review);
    !fix.trim().is_empty() && hits(&fix) == 0 && hits(draft) > 0
}

/// moot.js weakFix: a corrected answer that is nearly the first one, or that brings in new things none of this turn's
/// look-ups say. None: it stands.
fn weak_fix(draft: &str, review: &str, tool_text: &str) -> Option<Weak> {
    let fix = corrected_part(review);
    if fix.trim().is_empty() {
        return None;
    }
    let (d, f) = (topic_words(draft), topic_words(&fix));
    if f.is_empty() || d.is_empty() {
        return None;
    }
    let same = f.iter().filter(|w| d.contains(*w)).count();
    if same as f64 / (d.len() + f.len() - same) as f64 >= 0.8 {
        return Some(Weak::Copy);
    }
    if tool_text.trim().is_empty() {
        return None;
    }
    let fresh: Vec<&String> = f.iter().filter(|w| !d.contains(*w)).collect();
    if fresh.len() < 3 {
        return None;
    }
    let looked = topic_words(tool_text);
    if fresh.iter().filter(|w| looked.contains(**w)).count() >= 2 {
        None
    } else {
        Some(Weak::Ungrounded)
    }
}

/// moot.js mootMinutes for one check, in Lightsmith's words.
#[cfg(test)]
fn moot_minutes(rev: &str, text: &str, fix: Fix) -> String {
    let _ = rev;
    moot_minutes_of(&[MootRound::Checked(verdict_of(text, fix), fix)])
}

/// One round of the second look: a check (its verdict and what became of its corrected answer) or a fix.
#[derive(Clone, Copy)]
enum MootRound {
    Checked(&'static str, Fix),
    Fixed(&'static str),
    /// The check of a coding job's research or plan at Max effort (phasedWork's gate): the phase, and whether it was fine.
    Gate(&'static str, bool),
    /// The model judged another round wouldn't help.
    Settled,
    /// The same check and the same fix came back, even a different way.
    Stuck,
}

/// moot.js verdict, as the minutes say it (an off-topic correction has no clear verdict).
fn verdict_of(text: &str, fix: Fix) -> &'static str {
    if fix.off_topic {
        "no clear verdict"
    } else if looks_right(text) {
        "looks right"
    } else if jsre::test("needs fixes", "i", text) {
        "needs fixes"
    } else {
        "no clear verdict"
    }
}

/// moot.js mootMinutes, in Lightsmith's words: each round, then the result.
fn moot_minutes_of(rounds: &[MootRound]) -> String {
    let mut checks = 0;
    let gated = rounds.iter().any(|r| matches!(r, MootRound::Gate(..)));
    let words: Vec<String> = rounds
        .iter()
        .map(|r| match r {
            MootRound::Checked(v, _) => {
                checks += 1;
                if checks > 1 {
                    format!("checked again: {v}")
                } else if gated {
                    format!("checked the answer: {v}")
                } else {
                    v.to_string()
                }
            }
            MootRound::Fixed(copy) => format!("{copy} fixed what was found"),
            MootRound::Gate(phase, ok) => format!("checked the {phase}: {}", if *ok { "fine" } else { "needs fixes" }),
            MootRound::Settled => "settled: another round wouldn't help".into(),
            MootRound::Stuck => "stuck: the same check and the same fix twice, even a different way".into(),
        })
        .collect();
    let last = rounds.iter().rev().find_map(|r| match r {
        MootRound::Checked(v, f) => Some((*v, *f)),
        _ => None,
    });
    let end = match (last, rounds.last()) {
        (None, _) => "",
        (_, Some(MootRound::Settled)) => "Result: improved until another round wouldn't help; the review's small points left are above.",
        (_, Some(MootRound::Stuck)) => "Result: stuck, not finished. The review's points above are still open.",
        (_, Some(MootRound::Fixed(_))) => "Result: fixes made; the review hasn't checked them again.",
        (Some(("looks right", _)), _) => "Result: checked, nothing open.",
        (Some((_, f)), _) if f.off_topic => "Result: kept the first answer. The review's corrected answer was about something other than the question, so it was set aside.",
        (Some((_, f)), _) if f.weak == Some(Weak::Copy) => "Result: kept the first answer. The review's points are above as a note: the corrected answer was nearly the same as the first one.",
        (Some((_, f)), _) if f.weak == Some(Weak::Ungrounded) => "Result: kept the first answer. The review's points are above as a note: the corrected answer added nothing from what was looked up this turn.",
        (Some((_, f)), _) if f.corrected => "Result: use the review's corrected answer above.",
        _ => "Result: not finished. The review's points above are still open.",
    };
    js::trim(&format!("**Second look done:** {}. {end}", words.join(" \u{b7} "))).to_string()
}

/// moot.js mootOpening: `base` is how long the chat was before the turn. The draft and the check are on the main brain
/// (other slots and session brains are refused before this).
fn moot_opening(env: &Env, effort: Effort, base: usize) -> Built<String> {
    let rev = hats::reviewer_name(env)?;
    let model = env.cfg.pointer("/models/bob").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("the main brain");
    let review = review_model(&env.cfg).unwrap_or_else(|| model.to_string());
    let _ = (rev, base);
    let extra = if effort == Effort::Extreme { ", and for code also checks the research and the plan before anything changes" } else { "" };
    Ok(format!("Second look: a draft on {model}, then a review on {review}{extra}. Slower, more careful."))
}

/// solo-effort.js soloOpening.
fn solo_opening(max: bool) -> &'static str {
    if max {
        "Max effort: a plan in small jobs, a check of the plan, each job on its own, then a check of the whole. Slowest."
    } else {
        "High effort: a plan, the steps, then a review of the work, improved until it holds up."
    }
}

/// m.text ?? m.content
pub(crate) fn hats_text(m: &Value) -> String {
    m.get("text").filter(|v| !v.is_null()).or_else(|| m.get("content")).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Each message before the newest one with the turn note it was sent with just before it.
fn with_old_notes(list: Vec<Value>) -> Vec<Value> {
    let newest = list.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
    let mut out = Vec::with_capacity(list.len() * 2);
    for (i, m) in list.into_iter().enumerate() {
        if let Some(note) = m[NOTE].as_str().filter(|_| i < newest && m["role"] == "user") {
            out.push(json!({ "role": "system", "content": note }));
        }
        out.push(m);
    }
    out
}

/// brain-words.js meanwhileNear: a note just before the latest user message.
fn meanwhile_near(list: Vec<Value>, line: &str) -> Vec<Value> {
    if line.is_empty() {
        return list;
    }
    let note = json!({ "role": "system", "content": line });
    let mut list = list;
    match list.iter().rposition(|m| m["role"] == "user") {
        Some(at) => list.insert(at, note),
        None => list.push(note),
    }
    list
}

/// loop-help.js pastedText: 3000 characters or more once links are taken out.
fn pasted_text(text: &str) -> bool {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("http") {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let scheme = if tail.starts_with("https://") { 8 } else if tail.starts_with("http://") { 7 } else { 0 };
        let body = &tail[scheme.max(4)..];
        let n = body.find(char::is_whitespace).unwrap_or(body.len());
        if scheme == 0 || n == 0 {
            out.push_str(&tail[..4]);
            rest = &tail[4..];
        } else {
            rest = &body[n..];
        }
    }
    out.push_str(rest);
    js_len(out.trim()) >= 3000
}

/// moot.js nonAnswer: a draft that is a tool step written out as text.
fn non_answer(text: &str, tools: &[String]) -> bool {
    let s = text.trim().trim_matches(|c: char| c == '*' || c == '_' || c == '`' || c.is_whitespace());
    if s.is_empty() {
        return true;
    }
    if js_len(s) > 300 || s.contains("\n\n") {
        return false;
    }
    let first: String = s.chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_').collect();
    let named = first.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && first.contains('_') && !first.starts_with('_') && {
        let after = s[first.len()..].chars().next();
        !after.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if !named {
        return false;
    }
    if tools.contains(&first) {
        return true;
    }
    // /^\S+\s*(?:\(|with\b|:)/
    let head = s.split(char::is_whitespace).next().unwrap_or("");
    head.contains('(') || head.contains(':') || {
        let rest = s[head.len()..].trim_start();
        rest.starts_with('(') || rest.starts_with(':') || (rest.starts_with("with") && !rest[4..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'))
    }
}

/// brain-words.js staleHandErrors: a Hand tool that failed in an earlier turn is shown as possibly out of date (the Hand
/// may have been fixed or switched on since), so the model calls it again instead of repeating the old error.
fn stale_hand_errors(view: &mut [Value], before: usize) {
    for m in view.iter_mut().take(before) {
        let hand = m["role"] == "tool" && m.get("tool_name").and_then(Value::as_str).is_some_and(tools::hand_tool);
        let failed = match m.get("ok") {
            Some(Value::Bool(ok)) => !ok,
            _ => js::string(m.get("content")).starts_with("Error:"),
        };
        if hand && failed {
            let text = js::string(m.get("content"));
            let text = text.strip_prefix("Error:").map(|t| t.trim_start()).unwrap_or(&text);
            m["content"] = json!(format!("(An earlier try failed: {}. That may be out of date, because Bob's Hands can be fixed or switched on since. To do it now, call the tool again; don't repeat this.)", js::slice(text, 193)));
        }
    }
}


#[cfg(test)]
mod moot_fix_tests {
    use super::*;

    #[test]
    fn each_step_thinks_as_much_as_its_effort_level_says() {
        use Phase::*;
        let row = |e: Effort| [Research, Plan, Do, Review, Fix, Answer].map(|p| effort_think(e, p));
        assert_eq!(row(Effort::Low), [Think::Off; 6]);
        assert_eq!(row(Effort::Medium), [Think::Low, Think::Low, Think::Off, Think::Low, Think::Off, Think::Off]);
        assert_eq!(row(Effort::High), [Think::High, Think::High, Think::Low, Think::High, Think::Low, Think::Low]);
        assert_eq!(row(Effort::Extreme), [Think::High, Think::XHigh, Think::High, Think::High, Think::High, Think::High]);
    }

    #[test]
    fn the_minutes_say_when_the_loop_settled_or_got_stuck() {
        let bad = MootRound::Checked("needs fixes", Fix::default());
        let m = moot_minutes_of(&[bad, MootRound::Fixed("Workbench"), bad, MootRound::Settled]);
        assert!(m.ends_with("Result: improved until another round wouldn't help; the review's small points left are above."), "{m}");
        let m = moot_minutes_of(&[bad, MootRound::Fixed("Workbench"), bad, MootRound::Stuck]);
        assert!(m.ends_with("Result: stuck, not finished. The review's points above are still open."), "{m}");
    }

    #[test]
    fn a_corrected_answer_about_something_else_is_set_aside() {
        let q = "What is a good name for a cat?";
        let draft = "Biscuit is a good name for a cat: short and friendly.";
        assert!(off_topic_fix(q, draft, "Needs fixes: wrong.\nCorrected answer: Install the printer driver first."));
        assert!(!off_topic_fix(q, draft, "Needs fixes: add one.\nCorrected answer: Biscuit or Pepper are good names for a cat."));
        assert!(!off_topic_fix(q, draft, "Looks right."));
    }

    #[test]
    fn a_near_copy_or_an_ungrounded_fix_stays_a_note() {
        let draft = "Biscuit works well: short, friendly, easy to call across rooms.";
        assert_eq!(weak_fix(draft, "Corrected answer: Biscuit works well: short, friendly, easy to call across rooms.", ""), Some(Weak::Copy));
        let looked = "Pepper Miso Juniper are popular names this year";
        assert_eq!(weak_fix(draft, "Corrected answer: Pumpkin, Waffles, Noodle and Turnip suit kittens.", looked), Some(Weak::Ungrounded));
        assert_eq!(weak_fix(draft, "Corrected answer: Pepper, Miso and Juniper are popular names.", looked), None);
        // No look-ups this turn: the correction stands.
        assert_eq!(weak_fix(draft, "Corrected answer: Pumpkin, Waffles, Noodle and Turnip suit kittens.", ""), None);
    }

    #[test]
    fn the_minutes_say_what_became_of_the_correction() {
        let m = moot_minutes("Review", "Needs fixes: x\nCorrected answer: y", Fix { corrected: true, ..Fix::default() });
        assert_eq!(m, "**Second look done:** needs fixes. Result: use the review's corrected answer above.");
        let m = moot_minutes("Review", "Needs fixes: x\nCorrected answer: y", Fix { off_topic: true, ..Fix::default() });
        assert!(m.starts_with("**Second look done:** no clear verdict. Result: kept the first answer."));
    }
}
