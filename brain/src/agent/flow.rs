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
use super::prompt::{self, js_len};
use super::request::{self, family_of, Ask, Think};
use super::tools::{self, Groups};
use super::{check_settings, is_true, unsupported, who, words, Built, Effort, Env};
use serde_json::{json, Value};

/// The chat memory the Low chat brain is loaded with on a brain file whose own length can't be read (fitCtx; the
/// recordings' brain files are stand-ins). A brain loaded with a size sends it as max_tokens.
const LOW_CTX: u64 = 32768;
/// solo-effort.js: replies a Max or High job may make in all (SOLO_CALLS), and what each review counts (REVIEW_STEPS).
const SOLO_CALLS: usize = 96;
const REVIEW_STEPS: usize = 6;
const ANSWER_RESERVE: usize = 8;
const SOLO_ROUNDS: usize = 2;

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
}

impl Clock {
    pub fn text(&self) -> Built<String> {
        if self.zone != "UTC" {
            return unsupported(format!("the clock in the {} time zone (only UTC is ported)", self.zone));
        }
        Ok(format!("{} ({})", en_ca(self.start_ms + self.step_ms * self.sent), self.zone))
    }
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
    fn result(&self, id: &str) -> Built<Value> {
        match self.results.iter().find(|m| m["role"] == "tool" && m.get("tool_call_id").and_then(Value::as_str) == Some(id)) {
            Some(m) => Ok(json!({ "role": "tool", "tool_name": m.get("tool_name").cloned().unwrap_or(Value::Null), "content": m.get("content").cloned().unwrap_or(json!("")), "tool_call_id": id })),
            None => unsupported(format!("a tool result for call {id} that the script doesn't have")),
        }
    }
}

/// Where the answers and tool results of a turn come from.
pub trait Driver {
    /// The model's answer to one request (`body`, exactly as sent), as Bob keeps it in the chat: content, and calls
    /// with their arguments as objects. `review` is the reviewer copy's request (brain-hats.js wearHat).
    fn reply(&mut self, body: &Value, review: bool) -> Built<Value>;
    /// One tool call's result, as the tool message Bob keeps (brain-run-on.js toolMessage). `msgs` is the job's chat.
    fn tool(&mut self, call: &Value, msgs: &[Value]) -> Built<Value>;
    /// The user's message is going into the chat (Node gives it a time and an id and says "asked").
    fn asked(&mut self, _user: &mut Value) {}
    /// A round of tool calls is over and the loop goes on to its next step.
    fn round_done(&mut self) {}
    /// Stop was pressed: the loop ends before its next step (brain-run-on.js, item 244).
    fn stopped(&self) -> bool {
        false
    }
}

impl Driver for Script<'_> {
    fn reply(&mut self, _body: &Value, _review: bool) -> Built<Value> {
        Ok(Script::reply(self))
    }
    fn tool(&mut self, call: &Value, _msgs: &[Value]) -> Built<Value> {
        self.result(call["id"].as_str().unwrap_or(""))
    }
}

/// Which part of a Max job a run of the loop is (solo-effort.js phase).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    None,
    Plan,
    Do,
    Answer,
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
}

/// One turn of a chat: the history before it, the user's words and the Effort. Returns the requests, in order, and
/// the conversation after the turn.
pub fn replay(env: &Env, history: Vec<Value>, text: &str, effort: &str, driver: &mut dyn Driver, clock: &mut Clock) -> Built<(Vec<Value>, Vec<Value>)> {
    let (mut msgs, mut sent) = (history, Vec::new());
    turn(env, &mut msgs, &mut sent, text, effort, driver, clock)?;
    Ok((sent, msgs))
}

/// One turn on `msgs` (the chat before it; the turn's messages are added to it as they come, so a turn that stops or
/// fails part way still leaves what it did, as Node's job copy does). The requests sent go in `sent`, also when the
/// turn stops or fails part way.
pub fn turn(env: &Env, msgs: &mut Vec<Value>, sent: &mut Vec<Value>, text: &str, effort: &str, driver: &mut dyn Driver, clock: &mut Clock) -> Built<()> {
    check_settings(&env.cfg)?;
    check_env(env)?;
    let solo = is_true(&env.cfg, "/soloEffort");
    let mut t = Turn { env, text: text.to_string(), effort: Effort::parse(effort), solo, msgs: std::mem::take(msgs), sent: Vec::new(), driver, clock, ran: false };
    let base = t.msgs.len();
    let done = match (solo, t.effort) {
        (true, Effort::High) => t.solo_high(),
        (true, Effort::Extreme) => t.solo_max(),
        _ => t.run_on("", Phase::None, false, None).and_then(|_| if !solo && t.effort.careful() { t.moot(base) } else { Ok(()) }),
    };
    *msgs = std::mem::take(&mut t.msgs);
    *sent = std::mem::take(&mut t.sent);
    done
}

/// What about the computer and the brain this slice can't build for yet.
fn check_env(env: &Env) -> Built<()> {
    if env.max_ctx.is_some() {
        return unsupported("a brain file that says its own context length (fitCtx)");
    }
    let models = env.cfg.get("models").and_then(Value::as_object);
    if let Some(m) = models {
        for (k, v) in m {
            if k != "bob" && v.as_str().is_some_and(|s| !s.is_empty()) {
                return unsupported(format!("a brain in the {k} slot"));
            }
        }
    }
    if env.cfg.get("stepThinking") == Some(&Value::Bool(false)) {
        return unsupported("thinking on every step (Think to plan and review switched off)");
    }
    if env.cfg.get("timeZone").and_then(Value::as_str).is_some_and(|z| !z.is_empty() && z != "UTC") {
        return unsupported("a time zone other than UTC");
    }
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
        match self.env.cfg.pointer("/models/bob").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(m) => Ok(m.to_string()),
            None => unsupported("no brain in the main slot (Node says so in the chat)"),
        }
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
    fn run_on(&mut self, note: &str, phase: Phase, no_tools: bool, left: Option<usize>) -> Built<()> {
        let env = self.env;
        let who = who(&env.cfg);
        let again = self.ran && self.msgs.iter().rev().find(|m| m["role"] == "user").is_some_and(|u| hats_text(u).starts_with(&self.text));
        if self.ran && !again {
            return unsupported("a later part of the job whose ask is no longer the chat's last message");
        }
        self.ran = true;
        if again {
            self.msgs.push(hidden(note));
        } else {
            prompt::settle_old(&mut self.msgs);
            let mut user = json!({ "role": "user", "content": self.text });
            self.driver.asked(&mut user);
            self.msgs.push(user);
        }
        let turn_start = if again { self.msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0) } else { self.msgs.len() - 1 };
        let turn_no = self.msgs.iter().filter(|m| m["role"] == "user").count();
        if turn_no % 20 == 7 {
            return unsupported("a turn with a moment with the cat (turns 7, 27, 47 ...: Node picks it by the real clock)");
        }
        // The hidden notes a first run adds before its first step (brain-run-on.js), when they apply.
        if !again && !no_tools && pasted_text(&self.text) {
            return unsupported("a long pasted text (loop-help.js PASTED_NOTE)");
        }
        if !again && !no_tools && phase != Phase::Plan && may_ask_steps(&self.text) {
            return unsupported("an ask that may hold two or more things to do (job-steps.js planLine)");
        }
        if !again && !note.is_empty() {
            self.msgs.push(hidden(note));
        }
        // The brain: Low is the chat brain with thinking off; Medium and up draft on the big brain (moot.js draftBrain).
        let model = self.model()?;
        let family = family_of(&model);
        let (think, loaded_ctx) = match self.effort {
            Effort::Low => (Think::Off, Some(LOW_CTX)),
            Effort::Medium => (Think::Medium, None),
            _ => (Think::High, None),
        };
        let groups = Groups::start(env, &self.text, family)?;
        let state = prompt::real_state(env, &model, "Normal", 0);
        let turn_time = self.clock.text()?;
        let mut note_text = prompt::turn_note(env, &turn_time, &state, self.effort, self.solo);
        if !env.recalled.is_empty() {
            note_text = format!("{note_text}\n\n{}", env.recalled);
        }
        let mut tools = if no_tools { Vec::new() } else { groups.front_desk_tools(env)? };
        if self.solo && phase == Phase::Plan {
            tools.retain(|t| tools::look_only(t["function"]["name"].as_str().unwrap_or("")));
        }
        let max_steps = left.map(|l| l.max(2));
        let last_round = false;
        for step in 0.. {
            if self.driver.stopped() {
                return unsupported("Stopped.");
            }
            let tool_ran = self.msgs[turn_start..].iter().any(|m| m["role"] == "tool");
            if max_steps == Some(step + 1) && tool_ran && !no_tools {
                return unsupported("the last step of a capped run (a few extra steps once a turn, then no tools)");
            }
            let step_tools: &[Value] = if no_tools { &[] } else { &tools };
            let think_now = self.step_think(think, phase, tool_ran && !no_tools, last_round);
            // loopView: old results tidied once the chat is long, and the "where we are" note last.
            let size: usize = self.msgs.iter().map(|m| js_len(m.get("content").and_then(Value::as_str).unwrap_or(""))).sum::<usize>() / 3;
            if size as f64 > loaded_ctx.unwrap_or(32768) as f64 * 0.5 {
                return unsupported("a chat long enough that older tool results are set aside (loop-help.js tidyOld)");
            }
            if self.msgs[..turn_start].iter().any(|m| m["role"] == "tool" && m.get("tool_name").and_then(Value::as_str).is_some_and(tools::hand_tool)) {
                return unsupported("an older Hand tool result in the chat (brain-words.js staleHandErrors)");
            }
            let mut view: Vec<Value> = self.msgs.clone();
            let track = if last_round { words::LAST_ROUND_NOTE.replace("{{WHO}}", &who) } else { prompt::on_track_note(&self.text, &self.msgs[turn_start..], step, max_steps, &who) };
            if !track.is_empty() {
                view.push(json!({ "role": "system", "content": track }));
            }
            // Worked out at every step, as Node does: it reads the memory file each time, so a fact remembered in this turn
            // is in the next step's system prompt (the prefix changes there, in Node too).
            let steady = prompt::with_limits(env, prompt::system_prompt(env, None, words::NOW_IN_NOTE, None), Some(&groups), None)?;
            let mut messages = vec![json!({ "role": "system", "content": steady })];
            messages.extend(meanwhile_near(view, &note_text));
            let reply = self.send(&Ask { model: &model, messages: &messages, tools: step_tools, loaded_ctx, think: think_now, coding: false }, false)?;
            let calls = calls_of(&reply).cloned();
            self.msgs.push(reply);
            let Some(calls) = calls else { break };
            if no_tools {
                return unsupported("tool calls written in a step that offers no tools");
            }
            for c in &calls {
                let r = self.driver.tool(c, &self.msgs)?;
                self.msgs.push(r);
            }
            self.driver.round_done();
        }
        Ok(())
    }

    /// step-thinking.js stepThink, and solo-effort.js soloThink for Effort on one brain.
    fn step_think(&self, think: Think, phase: Phase, doing: bool, last_round: bool) -> Think {
        if self.solo {
            return match self.effort {
                Effort::Low => Think::Off,
                // Node's soloThink returns 'high' for every Max request (each step, the answer). The owner's rule
                // (Dec 1) is thinking on plan and review steps only, at every Effort: Max thinks on its plan (the
                // reviews pass their own setting to `reviewer`), and its steps and answer don't. A deliberate
                // difference from Node (MAP.md, tests/prompts.rs DELIBERATE).
                Effort::Extreme => {
                    if phase == Phase::Plan {
                        Think::High
                    } else {
                        Think::Off
                    }
                }
                _ => {
                    let p = match phase {
                        Phase::None if last_round => Phase::Answer,
                        Phase::None if doing => Phase::Do,
                        Phase::None => Phase::Plan,
                        p => p,
                    };
                    if p == Phase::Plan {
                        if think == Think::Off { Think::On } else { think }
                    } else {
                        Think::Off
                    }
                }
            };
        }
        if think == Think::Off || last_round {
            think
        } else if doing {
            Think::Off
        } else {
            think
        }
    }

    /// brain-hats.js wearHat for the reviewer copy: its own system prompt (with the time it is now), the handoff and
    /// the job, then its steps. Returns what it wrote.
    fn reviewer(&mut self, task: &str, think: Think, max_steps: Option<usize>, no_tools: bool) -> Built<String> {
        let env = self.env;
        let who = who(&env.cfg);
        let model = self.model()?;
        let copy = hats::reviewer_name(env)?;
        let now = self.clock.text()?;
        let sys = prompt::with_limits(env, prompt::system_prompt(env, Some(prompt::Hat::Reviewer), &now, Some(&copy)), None, Some(prompt::Hat::Reviewer))?;
        let packet = hats::handoff(env, &self.msgs, &self.text)?;
        let mut messages = vec![json!({ "role": "system", "content": sys }), json!({ "role": "user", "content": format!("{packet}## The job\n{task}") })];
        let tools = if no_tools { Vec::new() } else { tools::reviewer_tools(env)? };
        // Its first step (hatView): the last-step note when that is the only step (Max's plan check); "where we are"
        // needs two rounds of tool calls, so not yet. A review that calls tools stops the replay below: the results
        // its tools gave are not in the saved chat.
        if max_steps == Some(1) {
            messages.push(json!({ "role": "system", "content": words::LAST_ROUND_NOTE.replace("{{WHO}}", &who) }));
        }
        let reply = self.send(&Ask { model: &model, messages: &messages, tools: &tools, loaded_ctx: None, think, coding: false }, true)?;
        if calls_of(&reply).is_some() {
            return unsupported("a review that calls tools (their results aren't in the saved chat to replay)");
        }
        let said = reply["content"].as_str().unwrap_or("").to_string();
        Ok(if said.is_empty() { "(No answer.)".into() } else { said })
    }

    /// moot.js runMoot at High and Extreme with Effort on one brain off: the draft, then the reviewer's check.
    fn moot(&mut self, base: usize) -> Built<()> {
        let added = &self.msgs[base..];
        let Some(draft) = added.iter().rev().find(|m| m["role"] == "assistant" && m.get("tool_calls").is_none() && m["content"].as_str().is_some_and(|s| !s.is_empty())) else { return Ok(()) };
        let draft = draft["content"].as_str().unwrap_or("").to_string();
        let used: Vec<String> = added.iter().filter_map(calls_of).flatten().filter_map(|c| c.pointer("/function/name").and_then(Value::as_str).map(str::to_string)).collect();
        if used.iter().any(|n| ["make_image", "make_video", "make_music", "make_sound", "workshop_run"].contains(&n.as_str())) {
            return Ok(());
        }
        if js_len(&draft) < 200 && used.is_empty() {
            return Ok(()); // a short reply: no second look
        }
        if non_answer(&draft, &used) {
            return unsupported("a draft that came out as a tool step (the moot's own end line)");
        }
        let who = who(&self.env.cfg);
        let tool_text: String = added.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap_or("")).collect::<Vec<_>>().join("\n");
        let text = self.reviewer(&hats::check_task(&self.text, &who), Think::High, None, false)?;
        let copy = hats::reviewer_name(self.env)?;
        self.msgs.push(json!({ "role": "assistant", "content": format!("{copy}, second look: {text}"), "moot": "check" }));
        if !looks_right(&text) && (tool_text.contains("edit_file") || tool_text.contains("write_file") || used.iter().any(|n| n == "edit_file" || n == "write_file")) {
            return unsupported("the workbench copy's fix round after the check (code changed this turn)");
        }
        Ok(())
    }

    /// Replies the job has made so far, plus each review at its most (solo-effort.js spent), and what is left.
    fn left(&self, start: usize, reviews: usize) -> usize {
        let spent = self.msgs[start..].iter().filter(|m| m["role"] == "assistant" && m.get("moot").is_none()).count() + reviews * REVIEW_STEPS;
        SOLO_CALLS.saturating_sub(spent)
    }

    /// The last thing Bob said since `from`, as the chat shows it.
    fn last_said(&self, from: usize) -> String {
        self.msgs[from..].iter().rev().find(|m| m["role"] == "assistant" && calls_of(m).is_none() && m.get("moot").is_none() && m["content"].as_str().is_some_and(|s| !s.trim().is_empty())).and_then(|m| m["content"].as_str()).unwrap_or("").to_string()
    }

    /// One of his own reviews (soloRun check).
    fn self_review(&mut self, start: usize, reviews: &mut usize, better: bool) -> Built<String> {
        *reviews += 1;
        let who = who(&self.env.cfg);
        let task = hats::review_task(&self.text, &who, true, &hats::solo_ledger(&self.msgs, start), better);
        let text = self.reviewer(&task, Think::Medium, Some(REVIEW_STEPS), false)?;
        self.msgs.push(json!({ "role": "assistant", "content": format!("My own review: {text}"), "moot": "check" }));
        Ok(text)
    }

    /// soloRun finish: the shown reply must hold the result.
    fn solo_finish(&mut self, start: usize) -> Built<()> {
        let last = self.msgs[start..].iter().rev().find(|m| m["role"] == "assistant" && calls_of(m).is_none() && m.get("moot").is_none());
        if last.is_some_and(|m| !hats::weak_answer(m["content"].as_str().unwrap_or(""))) {
            return Ok(());
        }
        unsupported("an answer that doesn't hold the result (one more go: ANSWER_AGAIN)")
    }

    /// Effort on one brain at High: the job, his own review, one round to improve it.
    fn solo_high(&mut self) -> Built<()> {
        let start = self.msgs.len();
        let mut reviews = 0;
        self.run_on("", Phase::None, false, None)?;
        if self.last_said(start).is_empty() {
            return Ok(());
        }
        let text = self.self_review(start, &mut reviews, false)?;
        if !looks_right(&text) {
            let note = hats::improve_note(&text, true, &hats::solo_ledger(&self.msgs, start));
            let left = self.left(start, reviews).max(2);
            self.run_on(&note, Phase::Do, false, Some(left))?;
        }
        self.solo_finish(start)
    }

    /// Effort on one brain at Max: a plan (looking only), its check, each step as its own job, the answer, its review.
    fn solo_max(&mut self) -> Built<()> {
        let start = self.msgs.len();
        let mut reviews = 0;
        let mut from = self.msgs.len();
        self.run_on(words::PLAN_NOTE, Phase::Plan, false, None)?;
        let mut plan = self.last_said(from);
        if hats::plan_steps(&plan).is_empty() {
            from = self.msgs.len();
            self.run_on(words::PLAN_AGAIN, Phase::Plan, false, None)?;
            let again = self.last_said(from);
            if !hats::plan_steps(&again).is_empty() {
                plan = again;
            }
        }
        let mut list = hats::plan_steps(&plan);
        if list.is_empty() {
            return unsupported("a Max job with no step-by-step plan (the tries leave the chat and it runs as one job)");
        }
        for n in 1..=SOLO_ROUNDS {
            if list.len() <= 1 {
                break;
            }
            reviews += 1;
            let text = self.reviewer(&hats::plan_gate_task(&plan), Think::Medium, Some(1), true)?;
            self.msgs.push(json!({ "role": "assistant", "content": format!("My own plan check: {text}"), "moot": "check" }));
            if looks_right(&text) || n == SOLO_ROUNDS {
                break;
            }
            from = self.msgs.len();
            self.run_on(&hats::replan_note(&text), Phase::Plan, false, None)?;
            let better = self.last_said(from);
            if !hats::plan_steps(&better).is_empty() {
                plan = better;
            }
        }
        list = hats::plan_steps(&plan);
        for (i, step) in list.iter().enumerate() {
            if i > 0 && self.left(start, reviews) <= ANSWER_RESERVE {
                return unsupported("a Max job that runs out of its budget before its last step");
            }
            let left = self.left(start, reviews).max(2);
            self.run_on(&hats::step_note(i + 1, list.len(), step, &plan), Phase::Do, false, Some(left))?;
        }
        let answer_from = self.msgs.len();
        let did = hats::done_note(&hats::solo_ledger(&self.msgs, start));
        self.run_on(&format!("{}{did}", words::ANSWER_NOTE), Phase::Answer, true, None)?;
        if hats::weak_answer(&self.last_said(answer_from)) {
            return unsupported("an answer that doesn't hold the result (one more go: ANSWER_AGAIN)");
        }
        for n in 1..=SOLO_ROUNDS {
            if n > 1 && self.left(start, reviews) < REVIEW_STEPS + 2 {
                break;
            }
            let text = self.self_review(start, &mut reviews, true)?;
            if looks_right(&text) {
                break;
            }
            let last = n == SOLO_ROUNDS || self.left(start, reviews) < REVIEW_STEPS + 4;
            let note = hats::improve_note(&text, last, &hats::solo_ledger(&self.msgs, start));
            let left = self.left(start, reviews).max(2);
            self.run_on(&note, Phase::Do, false, Some(left))?;
        }
        self.solo_finish(answer_from)
    }
}

/// m.text ?? m.content
fn hats_text(m: &Value) -> String {
    m.get("text").filter(|v| !v.is_null()).or_else(|| m.get("content")).and_then(Value::as_str).unwrap_or("").to_string()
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

/// Could job-steps.js askedSteps find two or more things to do? A question never; otherwise this answers yes whenever
/// two of its "doing" verbs are in the words, which covers every case Node finds (and a few it doesn't).
fn may_ask_steps(text: &str) -> bool {
    const DO: &[&str] = &["add", "put", "remind", "remember", "save", "write", "make", "draw", "paint", "create", "search", "look up", "find", "read", "open", "send", "convert", "email", "set", "fix", "run", "list", "delete", "move", "rename", "copy", "zip", "download", "fetch", "check", "schedule", "edit", "update", "change", "note", "jot", "book", "cancel", "remove"];
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() || js_len(&t) > 1200 || is_question(&t) {
        return false;
    }
    let low = t.to_ascii_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let mut found = 0;
    for v in DO {
        let mut from = 0;
        while let Some(i) = low[from..].find(v) {
            let at = from + i;
            if !word(low[..at].chars().next_back()) && !word(low[at + v.len()..].chars().next()) {
                found += 1;
            }
            from = at + v.len();
        }
    }
    found >= 2
}

/// job-steps.js QUESTION: /^(?:how|why|what|...|should)\b[^.!]*\?\s*$/i
fn is_question(t: &str) -> bool {
    const LEAD: &[&str] = &["how", "why", "what", "when", "where", "which", "who", "is", "are", "does", "do you", "can you tell", "could you tell", "should"];
    let low = t.to_ascii_lowercase();
    LEAD.iter().any(|w| {
        low.starts_with(w) && !low[w.len()..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') && {
            let rest = low[w.len()..].trim_end();
            rest.ends_with('?') && !rest.contains(['.', '!'])
        }
    })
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
