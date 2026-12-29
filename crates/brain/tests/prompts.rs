// Prompt parity: every request Bob's Node brain sent to its model server during a turn, rebuilt by the Rust agent
// (lightsmith_brain::agent::flow) from the same chat, settings, Effort and scripted replies, byte for byte.
//
//   Golden: cargo test --release -p lightsmith-brain --test prompts
//   Live:   BOB_APP=<bob>/app cargo test --release -p lightsmith-brain --test prompts
//           (records every case again from Bob's real brain with tests/prompts/record.mjs into a temp folder, then
//           compares against that; Node 20 or newer)
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test prompts
//           (writes tests/golden/prompts/*.json)
//
// The recordings ran on a fake computer (tests/prompts/fake-pc.mjs): a frozen clock, 32 GiB of memory with 20 free, a
// home in a temp folder written as <HOME>. The test passes the same to the builder; it never reads the real computer.

use lightsmith_brain::agent::flow::{self, Clock, Driver, Ran, Script};
use lightsmith_brain::agent::Built;
use lightsmith_brain::agent::{Can, Env, Os};
use lightsmith_brain::Home;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const HERE: &str = env!("CARGO_MANIFEST_DIR");

/// Cases Lightsmith runs differently on purpose (docs/handoffs/max-effort-workflows.md; unhobble rule 12): Bob 4ac3ae6
/// stopped reviewing a High or Max job on one brain after a fixed count (SOLO_ROUNDS 2); Lightsmith reviews until the
/// review says it looks right, the model judges another round wouldn't help, or it's stuck (done_loop.rs, Bob #501).
/// Each keeps Bob's recording: its first requests (the count given) must match Node's, and Rust must go on past where
/// Node stopped. The loop's own tests are `high_effort_reviews_until_it_looks_right` and the ones after it. A count of
/// 0 skips the case here.
const NOT_BOB: &[(&str, usize, &str)] = &[
    ("solo-high-improve", 3, "Bob stopped after one review and one improvement; Lightsmith reviews again"),
    ("solo-max-rounds", 4, "Bob went ahead after two plan checks; Lightsmith asks the model whether another round would help"),
    // 0: not replayed at all (Bob's recording has no result for the call it dropped); its own test checks it.
    ("seven-calls", 0, "Bob dropped the 7th call in a reply (handoffs issue 38); Lightsmith runs every call (unhobble rule 1; tests/live.rs every_call_in_a_reply_runs)"),
];

/// Cases this replay can't rebuild, because their requests hold what the tools really did on the computer, which the
/// recorded results alone don't give it. tests/live.rs runs each of them whole (the real tools in a temp home as long
/// as Bob's was) and compares every request byte for byte there.
const LIVE_ONLY: &[(&str, &str)] = &[
    ("quick-sees-job", "the messages about the job come in while it runs (the desk answers them and passes the note along)"),
    ("make-image", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("make-image-save", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("make-video", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("make-music", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("make-image-shelf", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("make-image-attached", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("save-as-named", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("save-as-tool", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("make-sound", "the painter and sound workshop are found on the computer (capabilities.js), and their programs run there"),
    ("ask-together", "the on-track note cuts a result at a length that counts the real home folder"),
    ("edit-file", "the on-track note cuts a result at a length that counts the real home folder"),
    ("together-some", "the on-track note cuts a result at a length that counts the real home folder"),
    ("run-recipe", "the on-track note cuts a result at a length that counts the real home folder"),
    ("run-command-refused", "the on-track note cuts a result at a length that counts the real home folder"),
    ("files-move-undo", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("files-tidy-zip", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("files-print", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("free-run-files", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("files-folder-offer", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("read-file-hands", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("read-first-look", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("calendar-file", "the calendars name their files by whole path, so they sit in the home's settings.json, which the live desk reads"),
    ("calendar-odd", "the calendars name their files by whole path, so they sit in the home's settings.json, which the live desk reads"),
    ("memory-recall", "the chat summary, topic notes and memory lines are read by the live desk at each message (brain-chats.js recall)"),
    ("pick-session", "a session switch ends the turn, saves the new session and runs the job again: the live desk's work (brain-turns.js)"),
    ("remember-no", "the reason typed on a refused card is kept by the live desk (server.js keepDenyNote)"),
    ("run-tests", "the test command is found from the project's files at the saved path, which the scripted replay doesn't write there"),
    ("solo-max-card", "Max's checked plan goes on the plan card through the live driver (solo-effort.js card), which the scripted replay doesn't have"),
    ("solo-max-card-change", "Max's checked plan goes on the plan card through the live driver (solo-effort.js card), which the scripted replay doesn't have"),
    ("solo-max-card-no", "Max's checked plan goes on the plan card through the live driver (solo-effort.js card), which the scripted replay doesn't have"),
    ("plan-net", "the plan safety net holds calls in the live driver (plan.js planGate), which the scripted replay doesn't have"),
    ("read-first-card", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("office-hand", "the Office Hand saves in folders on the computer, so its line needs the computer's details; LibreOffice's work is replayed"),
    ("security-hand", "the Security Hand reads and cleans files in folders on the computer, and its card's rows carry their paths"),
    ("browser-hand", "the Browser Hand's answer is Lightsmith's own (the computer's browser, none on the recording's computer), so the live replay runs the tool"),
    ("mcp-hand", "the connected apps are read from the data folder's mcp-servers.json, and the tools talk to the case's own app (a Node script the live replay starts)"),
    ("apps-hand", "Node saves a refused check's result (open_app's) without its tool_call_id, so the scripted replay has no result for that call; the live replay runs the Apps Hand's own check"),
    ("offer-setup", "the waiting-offer line comes from the card the tool put out"),
    ("offer-setup-on", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("sort-music", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("together-hands", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("together-hands-some", "the Files Hand works in folders on the computer, so its line needs the computer's details"),
    ("hand-off-promise", "the Switch it on card and the line under the reply come from the live driver (offer_hand)"),
    ("moot-fix-round", "Bob 4ac3ae6 trusted one fix at High; Lightsmith reviews it again (high_effort_code_is_fixed_until_the_review_is_happy)"),
    ("remember-forget", "the memory file as the remember tool left it (a forgotten line goes)"),
    ("memory-expiry", "the memory file as the remember tool left it (a line kept until a day)"),
    ("memory-where", "the memory lines that fit are read by the live desk at each message, and a tool on a project's file sets the project"),
    ("pins-recall", "pinned messages are read by the live desk at each message (brain-chats.js recall)"),
    ("quick-notes-auto", "Auto notes are read by the live desk at each message (brain-chats.js recall)"),
    ("remember-saved", "the memory file as the remember tool left it (a corrected line goes)"),
    ("pause-word", "a wait word sent while the job runs pauses it; \"go on\" runs it again"),
    ("pause-tool", "Pause and Resume in Tasks while the job runs: it carries on after its finished step"),
    ("stop-word", "a stop word sent while the job runs stops it"),
    ("delay-word", "a timed wait word pauses the job, which picks itself up when the time is up"),
    ("wrap-word", "a wrap word sent while the job runs: the next step wraps up"),
    ("queue-pickup", "a job queue.json held from the last run, which the desk picks up by itself when it starts"),
    ("queue-resume", "a job cut off by the last run, carried on from its finished step when the desk starts"),
    ("effort-mix","the memory the engine holds the brain with carries over from the last job and its settling"),
    ("hk-compact", "Sum up and carry on asks the housekeeping brain outside a turn (POST /api/chat/compact)"),
    ("hk-run", "Tidy up now asks the housekeeping brain outside a turn (POST /api/hk/run)"),
    ("hk-run-tags", "Tidy up now asks the housekeeping brain outside a turn (POST /api/hk/run)"),
    ("redo-again", "Try again changes the chat outside a turn (POST /api/chat/redo), and its note comes from the live desk"),
    ("redo-edit", "Edit changes the chat outside a turn (POST /api/chat/redo), and its note comes from the live desk"),
    ("guest-chat", "a guest chat is held in memory by the live desk, which also turns the memory tools away"),
    ("setup-answer", "a Set it up card answered outside a turn (POST /api/setup/answer), its job carrying on"),
    ("setup-answer-web", "a Set it up card answered outside a turn (POST /api/setup/answer)"),
    ("repo-work", "Bob leaves {{USER}} unfilled in a repository job's texts (self-work.js selfWorkParts); Lightsmith fills in the name"),
    ("packs-hand", "the packs' line in the Hands prompt reads the packs' folder and approvals in the live desk's home"),
    ("maker-hand", "make_tool asks a reviewer brain from inside the tool, and runs the new tool in the sandbox on the computer"),
];

fn read(p: &Path) -> Value {
    let text = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// "2026-03-14T09:26:00Z" in milliseconds since 1970.
fn parse_utc(s: &str) -> i64 {
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap();
    let (y, m, d, h, mi, sec) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    ((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000
}

/// The recordings to compare with: the golden files, or (with BOB_APP) a fresh recording from Bob's real brain.
fn recordings() -> PathBuf {
    let golden = Path::new(HERE).join("tests/golden/prompts");
    let record = std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1");
    let Ok(app) = std::env::var("BOB_APP") else {
        assert!(!record, "LIGHTSMITH_RECORD=1 needs a Bob checkout (BOB_APP)");
        eprintln!("prompts: no BOB_APP; comparing with the recorded requests in tests/golden/prompts/");
        return golden;
    };
    let out = if record { golden } else { std::env::temp_dir().join(format!("ls-prompts-live-{}", std::process::id())) };
    let ok = Command::new("node").arg(Path::new(HERE).join("tests/prompts/record.mjs")).arg(&app).arg(&out).status().expect("node runs the recorder");
    assert!(ok.success(), "the recorder failed");
    out
}

/// Bob's defaults for the More tools Lightsmith has on (self_help.rs ON_HERE), where a case doesn't say: off, and Text
/// in images on for the two brains Bob turned it on for. The recordings were made with them.
fn bob_more_tools(cfg: &mut Value) {
    let sees = matches!(cfg.pointer("/models/bob").and_then(Value::as_str), Some("qwen3.8-27b" | "qwen3.8:27b"));
    if !cfg["moreTools"].is_object() {
        cfg["moreTools"] = serde_json::json!({});
    }
    for k in ["passwords", "spellCheck", "meetingNotes", "pictureText"] {
        if cfg["moreTools"].get(k).is_none() {
            cfg["moreTools"][k] = serde_json::json!(k == "pictureText" && sees);
        }
    }
}

/// A home like the recorder's: config.example.json with the case's settings, and the case's files.
fn home_for(case: &Value, root: &Path) -> (Value, Home) {
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    // <HOME> in the settings is the temp folder, as record.mjs writes it.
    let settings = case.get("settings").map(|s| serde_json::from_str::<Value>(&s.to_string().replace("<HOME>", serde_json::to_string(&root.display().to_string()).unwrap().trim_matches('"'))).unwrap());
    if let (Some(c), Some(s)) = (cfg.as_object_mut(), settings.as_ref().and_then(Value::as_object)) {
        for (k, v) in s {
            c.insert(k.clone(), v.clone());
        }
    }
    bob_more_tools(&mut cfg);
    let home = root.join("home");
    std::fs::create_dir_all(home.join("inn/bob")).unwrap();
    for (rel, body) in case.get("files").and_then(Value::as_object).into_iter().flatten() {
        let f = home.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        if let Some(hex) = hex_file(body) {
            std::fs::write(f, hex).unwrap();
            continue;
        }
        // { base64 } alone is a binary file (a picture), as record.mjs writes it.
        let bin = body.as_object().filter(|o| o.len() == 1).and_then(|o| o.get("base64")).and_then(Value::as_str);
        let bytes = match (bin, body) {
            (Some(b), _) => lightsmith_brain::crypto::base64_decode(b),
            (None, Value::String(s)) => s.clone().into_bytes(),
            (None, v) => serde_json::to_string_pretty(v).unwrap().into_bytes(),
        };
        std::fs::write(f, bytes).unwrap();
    }
    // Pictures seeded from base64 (pictures on the reference shelf).
    for (rel, b64) in case.get("pictures").and_then(Value::as_object).into_iter().flatten() {
        let f = home.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, from_base64(b64.as_str().unwrap_or(""))).unwrap();
    }
    let file = root.join("config.json");
    std::fs::write(&file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let h = Home::new(file, Some(home), &cfg);
    (cfg, h)
}

/// Standard base64 back to bytes (a seeded picture).
fn from_base64(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bits: Vec<u8> = s.bytes().filter_map(val).collect();
    let mut out = Vec::new();
    for c in bits.chunks(4) {
        let n = c.iter().enumerate().fold(0u32, |a, (i, v)| a | (*v as u32) << (18 - 6 * i));
        out.push((n >> 16) as u8);
        if c.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if c.len() > 3 {
            out.push(n as u8);
        }
    }
    out
}

/// Where two request bodies first differ, for the failure message.
fn first_difference(want: &Value, got: &Value) -> String {
    for key in ["model", "tools", "stream", "max_tokens", "temperature", "top_p", "top_k", "min_p", "presence_penalty", "repeat_penalty", "chat_template_kwargs"] {
        if want.get(key) != got.get(key) {
            // Where the two first part, as for the messages below (a tools list is long).
            let (a, b) = (want.get(key).map(|v| v.to_string()).unwrap_or("-".into()), got.get(key).map(|v| v.to_string()).unwrap_or("-".into()));
            let from = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count().saturating_sub(80);
            return format!("{key}: want …{}, got …{}", a.chars().skip(from).take(300).collect::<String>(), b.chars().skip(from).take(300).collect::<String>());
        }
    }
    let (w, g) = (want["messages"].as_array().cloned().unwrap_or_default(), got["messages"].as_array().cloned().unwrap_or_default());
    for i in 0..w.len().max(g.len()) {
        if w.get(i) != g.get(i) {
            let (a, b) = (w.get(i).map(|v| v.to_string()).unwrap_or("-".into()), g.get(i).map(|v| v.to_string()).unwrap_or("-".into()));
            let at = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
            let from = at.saturating_sub(80);
            return format!("message {i}, at character {at}:\n  want …{}\n  got  …{}", a.chars().skip(from).take(240).collect::<String>(), b.chars().skip(from).take(240).collect::<String>());
        }
    }
    format!("key order or other keys: want {:?}, got {:?}", want.as_object().map(|o| o.keys().collect::<Vec<_>>()), got.as_object().map(|o| o.keys().collect::<Vec<_>>()))
}

/// The recorded script, plus what Bob's tools did outside the chat that a later step can see, and the Stop press:
/// - a `remember` that said "Remembered." added its line to the memory file, which the next step's system prompt
///   shows (Node reads the memory file at every step);
/// - a turn recorded with Stop pressed at its OK card ends before the next step, as Node's did.
struct Replay<'a, 's> {
    script: &'a mut Script<'s>,
    memory: PathBuf,
    /// The recording's day (YYYY-MM-DD), which Bob's remember writes on the line.
    day: String,
    stop_at_card: bool,
    stopped: bool,
    /// The chat's tool groups kept from its last messages, through the case's turns.
    sticky: &'a mut flow::Sticky,
    /// Quick follow-ups in long chats: every group the chat was offered (brain.steadyGroups).
    steady: &'a mut Vec<String>,
    /// The pictures attached to the turn's message (ids on the shelf), the shelf's folder, and the brains that see.
    refs: Vec<Value>,
    inn: PathBuf,
    vision: Vec<String>,
}

impl Driver for Replay<'_, '_> {
    fn pics(&self) -> Vec<Value> {
        lightsmith_brain::agent::pictures::pics_of(&self.inn, &self.refs)
    }
    fn pic_base64(&self, r: &Value) -> Option<String> {
        lightsmith_brain::refs::base64_of(&self.inn, r)
    }
    fn seen(&mut self, id: &str, text: &str) {
        lightsmith_brain::refs::set_seen(&self.inn, id, text);
    }
    fn sees(&self, model: &str) -> bool {
        self.vision.iter().any(|m| m == model)
    }
    fn sticky(&self) -> Vec<String> {
        self.sticky.groups()
    }
    fn keep_groups(&mut self, used: &[String], turns: u32) {
        self.sticky.keep(used, turns);
    }
    fn steady(&self) -> Vec<String> {
        self.steady.clone()
    }
    fn keep_steady(&mut self, loaded: &[String]) {
        for g in loaded {
            if !self.steady.contains(g) {
                self.steady.push(g.clone());
            }
        }
    }
    fn reply(&mut self, body: &Value, review: bool) -> Built<Value> {
        self.script.reply(body, review)
    }
    fn tool(&mut self, call: &Value, msgs: &[Value]) -> Built<Ran> {
        let r = Driver::tool(self.script, call, msgs)?;
        if call.pointer("/function/name") == Some(&Value::from("remember")) && r.text == "Remembered." {
            let fact = call.pointer("/function/arguments/fact").and_then(Value::as_str).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
            let mut text = std::fs::read_to_string(&self.memory).unwrap_or_default();
            text.push_str(&format!("- {fact} ({})\n", self.day));
            std::fs::create_dir_all(self.memory.parent().unwrap()).unwrap();
            std::fs::write(&self.memory, text).unwrap();
        }
        if self.stop_at_card && r.text.starts_with("The user said no.") {
            self.stopped = true;
        }
        Ok(r)
    }
    fn stopped(&self) -> bool {
        self.stopped
    }
}

/// Keys of a body that follow from the thinking switch: the switch itself and the sampling preset it picks.
const THINK_KEYS: &[&str] = &["chat_template_kwargs", "temperature", "top_p", "top_k", "min_p", "presence_penalty", "repeat_penalty"];

/// Deliberate differences from Node, each with its reason (the second is plain_prefix below):
///
/// The recordings are of Bob 4ac3ae6, before his Effort table (Dec 14 2026: solo-effort.js EFFORT_THINK), so how much a
/// step above Low thinks differs from them. Such a request must equal Node's in everything but the thinking switch and
/// the sampling preset that goes with it. `each_effort_level_thinks_by_its_table` checks the table itself.
fn deliberate(case: &Value, turn: &Value, want: &Value, got: &Value) -> Option<Result<(), String>> {
    if let Some(r) = plain_prefix(case, want, got) {
        return Some(r);
    }
    if serde_json::to_string(want).unwrap() == serde_json::to_string(got).unwrap() || turn["effort"].as_str().unwrap_or("low") == "low" && !helper_step(got) {
        return None;
    }
    let strip = |v: &Value| {
        let mut o = v.as_object().cloned().unwrap_or_default();
        for k in THINK_KEYS {
            o.remove(*k);
        }
        serde_json::to_string(&o).unwrap()
    };
    Some(if strip(want) == strip(got) { Ok(()) } else { Err(format!("a step differs from Node's beyond how much it thinks: {}", first_difference(want, got))) })
}

/// A helper copy's request (its job comes under "## The job"): at Low it doesn't think, where Bob 4ac3ae6 left it to the
/// model.
fn helper_step(body: &Value) -> bool {
    body["messages"].as_array().is_some_and(|m| m.iter().any(|x| x["role"] == "user" && x["content"].as_str().is_some_and(|c| c.contains("## The job\n"))))
}

/// The second deliberate difference: with the loop helpers off ("Better tool calling" off: toolHelp false or loopHelpOff
/// true) Node's plainLoop puts the turn time in the system prompt, before the chat, so the prefix changes every turn and
/// the server's cache is lost. Lightsmith keeps its steady system prompt (no time in it) and the turn note just before the
/// latest message, as with the helpers on. Everything else must equal Node's: the same chat in the same order, the same
/// tools and settings.
fn plain_prefix(case: &Value, want: &Value, got: &Value) -> Option<Result<(), String>> {
    let s = &case["settings"];
    let plain = s.get("toolHelp") == Some(&Value::Bool(false)) || s.get("loopHelpOff") == Some(&Value::Bool(true));
    if !plain {
        return None;
    }
    let (Some(w), Some(g)) = (want["messages"].as_array(), got["messages"].as_array()) else { return Some(Err("no messages".into())) };
    let head = g.first().and_then(|m| m["content"].as_str()).unwrap_or("");
    if !head.contains(lightsmith_brain::agent::words::NOW_IN_NOTE) {
        return Some(Err("with the loop helpers off the system prompt still carries the turn time".into()));
    }
    // Ours without its turn note (the system line just before the latest user message), Node's without its timed head.
    let mut g_rest: Vec<Value> = g[1..].to_vec();
    if let Some(at) = g_rest.iter().rposition(|m| m["role"] == "user") {
        if at > 0 && g_rest[at - 1]["role"] == "system" && g_rest[at - 1]["content"].as_str().is_some_and(|c| c.starts_with("Current date and time for")) {
            g_rest.remove(at - 1);
        }
    }
    if w[1..] != g_rest[..] {
        return Some(Err(format!("with the loop helpers off the chat differs from Node's: {}", first_difference(&Value::Array(w[1..].to_vec()), &Value::Array(g_rest)))));
    }
    let rest = |v: &Value| {
        let mut o = v.as_object().cloned().unwrap_or_default();
        o.remove("messages");
        serde_json::to_string(&o).unwrap()
    };
    Some(if rest(want) == rest(got) { Ok(()) } else { Err(format!("with the loop helpers off the request differs from Node's beyond the prompt's order: {}", first_difference(want, got))) })
}

/// Lightsmith's own find_files (Instant file search, on by default) is offered right after list_folder; Node has no such
/// tool. It is checked to sit there, then taken out, so the rest of the request is compared with Node's byte for byte.
fn without_find_files(g: &Value) -> Result<Value, String> {
    let Some(tools) = g.get("tools").and_then(Value::as_array) else { return Ok(g.clone()) };
    let name = |t: &Value| t["function"]["name"].as_str().unwrap_or("").to_string();
    let Some(at) = tools.iter().position(|t| name(t) == "find_files") else { return Ok(g.clone()) };
    if let Some(lf) = tools.iter().position(|t| name(t) == "list_folder") {
        if lf + 1 != at {
            return Err(format!("find_files is tool {at}, not right after list_folder ({lf})"));
        }
    }
    let mut out = g.clone();
    out["tools"].as_array_mut().unwrap().remove(at);
    Ok(out)
}

/// One recorded case, turn by turn. Returns how many requests matched, or what went wrong.
fn replay_case(file: &Path, default_clock: &str) -> Result<(usize, usize), String> {
    replay_case_as(file, default_clock, false)
}

/// One recorded case. With `qwen4`, each request is checked against Node's request of the same step with `qwen4_step`
/// instead of byte for byte.
fn replay_case_as(file: &Path, default_clock: &str, qwen4: bool) -> Result<(usize, usize), String> {
    let mut case = read(file);
    if qwen4 {
        // Only a Qwen recording is run again as Qwen 4: other families' tool sets differ (tools.rs tool_set).
        let model = case["settings"]["models"]["bob"].as_str().unwrap_or("").to_string();
        if !lightsmith_brain::agent::request::family_of(&model).is_some_and(|f| f.starts_with("qwen")) {
            return Ok((0, 0));
        }
        // A long coder's recording (Qwen3.6 35B: its long chat memory, retries that think it through) is about that
        // brain, so it isn't run again under another one.
        if regex::Regex::new(r"(?i)qwen3\.6[-_ ]?35b").unwrap().is_match(&model) {
            return Ok((0, 0));
        }
        // With the loop helpers off Lightsmith's prompt order differs from Bob's on purpose (plain_prefix); that is
        // checked on the recorded brain.
        let s = &case["settings"];
        if s.get("toolHelp") == Some(&Value::Bool(false)) || s.get("loopHelpOff") == Some(&Value::Bool(true)) {
            return Ok((0, 0));
        }
        // Every brain slot runs Qwen 4 (a Review slot brain too), so each step is checked for its effort.
        if let Some(m) = case["settings"]["models"].as_object_mut() {
            for (k, v) in m.iter_mut() {
                // The eyes brain stays as recorded: its request is compared byte for byte.
                if k != "eyes" && v.as_str().is_some_and(|s| !s.is_empty()) {
                    *v = Value::from("qwen4-35b-a3b");
                }
            }
        }
        // A brain that sees pictures is the same brain under its new name.
        if let Some(v) = case.get_mut("vision").and_then(Value::as_array_mut) {
            for m in v.iter_mut() {
                if m.as_str() == Some(model.as_str()) {
                    *m = Value::from("qwen4-35b-a3b");
                }
            }
        }
    }
    let name = case["case"].as_str().unwrap_or("?").to_string();
    if LIVE_ONLY.iter().any(|(c, _)| *c == name) || NOT_BOB.iter().any(|(c, n, _)| *c == name && *n == 0) {
        return Ok((0, 0));
    }
    let root = std::env::temp_dir().join(format!("ls-prompts-{}-{name}{}", std::process::id(), if qwen4 { "-qwen4" } else { "" }));
    let _ = std::fs::remove_dir_all(&root);
    let (cfg, home) = home_for(&case, &root);
    let env = Env {
        cfg,
        home,
        os: Os::Linux,
        home_dir: "<HOME>/home".into(),
        ram_total: 32 << 30,
        ram_free: 20 << 30,
        // The workshop is usable when it is switched on (setup.rs capabilities), as on the recording's computer.
        can: Can { workshop: case.pointer("/settings/workshop/enabled") == Some(&Value::Bool(true)), ..Can::default() },
        max_ctx: None,
        meaning_groups: Vec::new(),
        recalled: String::new(),
        // A case with stand-in service keys (cloud helpers) has a computer whose environment holds them.
        machine: case.get("keys").and_then(Value::as_object).map(|k| {
            let mut m = lightsmith_brain::Machine::test();
            m.env.extend(k.iter().map(|(n, v)| (n.clone(), v.as_str().unwrap_or("").to_string())));
            m
        }),
    };
    let mut clock = Clock { start_ms: parse_utc(case.get("clock").and_then(Value::as_str).unwrap_or(default_clock)), step_ms: case.get("clockStepMs").and_then(Value::as_i64).unwrap_or(0), sent: 0, zone: "UTC".into(), offset: None };
    let replies = case["replies"].as_array().cloned().unwrap_or_default();
    let chats = case["chats"].as_array().cloned().unwrap_or_default();
    let requests = case["requests"].as_array().cloned().unwrap_or_default();
    let mut script = Script { replies: &replies, next: 0, results: Vec::new() };
    let mut matched = 0;
    let mut deliberate_count = 0;
    let mut sticky = flow::Sticky::default();
    let mut steady = Vec::new();
    let result = (|| {
        for (i, turn) in case["turns"].as_array().cloned().unwrap_or_default().iter().enumerate() {
            // Bob's chats, in Lightsmith's wording (agent/house.rs), as the requests are compared.
            let lw = |v: Option<&Value>| lightsmith_brain::agent::house::value_as_lightsmith(v.unwrap_or(&Value::Null)).as_array().cloned().unwrap_or_default();
            let history = lw(chats.get(i));
            script.results = lw(chats.get(i + 1));
            // A copy's (hat's) tool results aren't in the saved chat; the requests that carry them back are.
            let carried: Vec<Value> = requests.iter().filter(|r| r["turn"].as_u64() == Some(i as u64)).flat_map(|r| r["body"]["messages"].as_array().cloned().unwrap_or_default()).filter(|m| m["role"] == "tool").collect();
            script.results.extend(lw(Some(&Value::Array(carried))));
            let day = case.get("clock").and_then(Value::as_str).unwrap_or(default_clock)[..10].to_string();
            let mut replay = Replay { script: &mut script, memory: env.home.inn_dir.join("bob-memory.md"), day, stop_at_card: turn["stopOn"] == "approval", stopped: false, sticky: &mut sticky, steady: &mut steady, refs: turn["refs"].as_array().cloned().unwrap_or_default(), inn: env.home.inn_dir.clone(), vision: case["vision"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
            let (mut msgs, mut sent) = (history, Vec::new());
            match flow::turn(&env, &mut msgs, &mut sent, turn["text"].as_str().unwrap_or(""), turn["effort"].as_str().unwrap_or("low"), &mut replay, &mut clock) {
                Ok(()) => {}
                Err(e) if replay.stopped && e.to_string().ends_with("Stopped.") => {}
                Err(e) => return Err(format!("{name} turn {i}: {e}")),
            }
            let mut want: Vec<&Value> = requests.iter().filter(|r| r["turn"].as_u64() == Some(i as u64)).map(|r| &r["body"]).collect();
            if let Some((_, n, _)) = NOT_BOB.iter().find(|(c, _, _)| *c == name) {
                if sent.len() <= *n {
                    return Err(format!("{name} turn {i}: Lightsmith should go on past Node's first {n} requests, but sent {}", sent.len()));
                }
                want.truncate(*n);
            }
            for (k, w) in want.iter().enumerate() {
                let w = &lightsmith_brain::agent::house::value_as_lightsmith(w); // Lightsmith's wording (agent/house.rs)
                let Some(g) = sent.get(k) else { if std::env::var("LS_DEBUG").is_ok() { for x in &sent { eprintln!("SENT {} tools {}: {}", x["model"], x["tools"].as_array().map_or(0, Vec::len), x["messages"].as_array().unwrap().iter().skip(1).map(|m| format!("{}: {}", m["role"], m["content"].to_string().chars().take(160).collect::<String>())).collect::<Vec<_>>().join("\n   ")); } } return Err(format!("{name} turn {i}: Node sent {} requests, Rust {}", want.len(), sent.len())) };
                let g = &without_find_files(&lightsmith_brain::agent::house::without_walk(g)).map_err(|e| format!("{name} turn {i}, request {k}: {e}"))?;
                // The eyes brain's request (another brain, not the chat brain) is compared as it is.
                if qwen4 && g["model"] != "qwen4-35b-a3b" {
                    if serde_json::to_string(w).unwrap() != serde_json::to_string(g).unwrap() {
                        return Err(format!("{name} turn {i}, request {k}: {}", first_difference(w, g)));
                    }
                    matched += 1;
                    continue;
                }
                if qwen4 {
                    qwen4_step(turn, w, g).map_err(|e| format!("{name} turn {i}, request {k}: {e}"))?;
                    matched += 1;
                    continue;
                }
                if let Some(d) = deliberate(&case, turn, w, g) {
                    d.map_err(|e| format!("{name} turn {i}, request {k}: {e}"))?;
                    deliberate_count += 1;
                    continue;
                }
                if serde_json::to_string(w).unwrap() != serde_json::to_string(g).unwrap() {
                    if std::env::var("LS_DEBUG").is_ok() {
                        let names = |v: &Value| v["tools"].as_array().map(|a| a.iter().map(|t| t["function"]["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).unwrap_or_default();
                        eprintln!("TOOLS want {:?}\n      got  {:?}", names(w), names(g));
                    }
                    return Err(format!("{name} turn {i}, request {k}: {}", first_difference(w, g)));
                }
                matched += 1;
            }
            if sent.len() != want.len() && !NOT_BOB.iter().any(|(c, _, _)| *c == name) {
                return Err(format!("{name} turn {i}: Node sent {} requests, Rust {}", want.len(), sent.len()));
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result.map(|_| (matched, deliberate_count))
}

#[test]
fn requests_match_node_byte_for_byte() {
    let dir = recordings();
    let cases = read(&Path::new(HERE).join("tests/prompts/cases.json"));
    let clock = cases["clock"].as_str().expect("cases.json has a clock").to_string();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    assert!(!files.is_empty(), "no recordings in {}", dir.display());
    let mut failed = Vec::new();
    let (mut total, mut differ) = (0, 0);
    for f in &files {
        match replay_case(f, &clock) {
            Ok((n, d)) => {
                total += n;
                differ += d;
            }
            Err(e) => failed.push(e),
        }
    }
    eprintln!("prompts: {total} requests in {} cases match Node byte for byte; {differ} differ only where meant to (how much a step thinks, the steady prompt with the loop helpers off); {} cases only in tests/live.rs", files.len() - failed.len() - LIVE_ONLY.len(), LIVE_ONLY.len());
    // A live recording is thrown away; the golden files never are, even in a checkout under the temp folder.
    if dir.starts_with(std::env::temp_dir()) && dir != Path::new(HERE).join("tests/golden/prompts") {
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(failed.is_empty(), "{} of {} cases differ:\n{}", failed.len(), files.len(), failed.join("\n\n"));
}

/// One step of Bob's Effort workflows as Lightsmith sends it with Qwen 4 as the main brain: it names a reasoning_effort
/// Qwen 4's template knows (one that names none thinks at Qwen 4's maximum), never above what its Effort level allows,
/// and is otherwise the step Bob sent.
fn qwen4_step(turn: &Value, node: &Value, ours: &Value) -> Result<(), String> {
    if let Some(problem) = lightsmith_brain::agent::request::qwen4_effort_problem(ours) {
        return Err(problem);
    }
    if ours["model"] != "qwen4-35b-a3b" {
        return Err(format!("sent to {} instead of Qwen 4", ours["model"]));
    }
    if ours.get("chat_template_kwargs").is_some() {
        return Err("a Qwen 4 request with chat_template_kwargs".into());
    }
    let effort = ours["reasoning_effort"].as_str().unwrap_or("");
    let allowed: &[&str] = match turn["effort"].as_str().unwrap_or("low") {
        // A reply that came back empty is asked again with the brain's own thinking (loop helpers "think").
        "low" => &["off", "low"],
        "medium" => &["off", "low"],
        "high" => &["low", "high"],
        _ => &["high", "xhigh"],
    };
    if !allowed.contains(&effort) {
        return Err(format!("a {} step with reasoning_effort {effort}", turn["effort"]));
    }
    let strip = |v: &Value| {
        let mut o = v.as_object().cloned().unwrap_or_default();
        for k in ["model", "reasoning_effort", "chat_template_kwargs", "temperature", "top_p", "top_k", "min_p", "presence_penalty", "repeat_penalty"] {
            o.remove(k);
        }
        o
    };
    // Everything else (messages, tools, the reply limit) is the step Bob sent, the brain's name aside.
    let mut n = strip(node);
    let mut o = strip(ours);
    for m in [&mut n, &mut o] {
        if let Some(Value::Array(msgs)) = m.get_mut("messages") {
            for x in msgs.iter_mut() {
                if let Some(Value::String(c)) = x.get_mut("content") {
                    *c = c.replace("qwen4-35b-a3b", "<brain>").replace("qwen3.6:27b", "<brain>");
                }
            }
        }
    }
    if n != o {
        return Err(format!("the step differs from Bob's beyond the brain and its thinking: {}", first_difference(&Value::Object(n), &Value::Object(o))));
    }
    Ok(())
}

/// Every recorded case (each Effort's workflow as Bob runs it: Low, Medium, High's moot, Max, and Effort on one brain
/// at Medium, High and Max) played again with Qwen 4 as the main brain: each step carries a reasoning_effort its
/// level allows, and is otherwise the step Bob sent.
#[test]
fn every_effort_step_on_qwen4_names_its_reasoning_effort() {
    let dir = Path::new(HERE).join("tests/golden/prompts");
    let cases = read(&Path::new(HERE).join("tests/prompts/cases.json"));
    let clock = cases["clock"].as_str().expect("cases.json has a clock").to_string();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let (mut total, mut failed) = (0, Vec::new());
    for f in &files {
        match replay_case_as(f, &clock, true) {
            Ok((n, _)) => total += n,
            Err(e) => failed.push(e),
        }
    }
    eprintln!("prompts: {total} steps checked for Qwen 4's reasoning_effort");
    assert!(failed.is_empty(), "{} of {} cases send a step wrong:\n{}", failed.len(), files.len(), failed.join("\n\n"));
    assert!(total > 100, "only {total} steps checked");
}

#[test]
fn clock_reads_like_en_ca() {
    assert_eq!(flow::en_ca(parse_utc("2026-03-14T09:26:00Z")), "Saturday, March 14, 2026 at 9:26 a.m.");
    assert_eq!(flow::en_ca(parse_utc("2026-12-31T00:05:00Z")), "Thursday, December 31, 2026 at 12:05 a.m.");
    assert_eq!(flow::en_ca(parse_utc("2024-02-29T12:00:00Z")), "Thursday, February 29, 2024 at 12:00 p.m.");
}

/// A setting or message this slice can't build for is refused by name, never sent differently from Node.
#[test]
fn unported_settings_and_groups_are_refused() {
    let root = std::env::temp_dir().join(format!("ls-prompts-refuse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let env = |cfg: Value| Env { cfg, home: home.clone(), os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let run = |e: &Env, text: &str| {
        let mut script = Script { replies: &[], next: 0, results: Vec::new() };
        let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
        flow::replay(e, Vec::new(), text, "low", &mut script, &mut clock).map(|(sent, _)| sent.len()).map_err(|e| e.to_string())
    };
    assert_eq!(run(&env(cfg.clone()), "Hello Bob"), Ok(1));
    // Web search is ported (the link opened first, Facts first): a turn with it on is built.
    let mut web = cfg.clone();
    web["webSearch"] = Value::Bool(true);
    assert_eq!(run(&env(web.clone()), "Hello Bob"), Ok(1));
    // Read what you were given is ported too.
    let mut read_first = web;
    read_first["readFirst"] = Value::Bool(true);
    assert_eq!(run(&env(read_first), "Hello Bob"), Ok(1));
    // The Run, Files and Office Hands and working without asking are ported; another Hand is refused by name.
    let mut run_hand = cfg.clone();
    run_hand["hands"] = serde_json::json!({ "enabled": true, "run": { "on": true } });
    assert_eq!(run(&env(run_hand.clone()), "Hello Bob"), Ok(1));
    // The Office Hand is ported too; its line needs the computer's details (the Hands folders), which this test has not.
    let mut office_hand = run_hand.clone();
    office_hand["hands"]["office"] = serde_json::json!({ "on": true });
    assert_eq!(run(&env(office_hand.clone()), "Hello Bob"), Ok(1));
    assert_eq!(run(&env(office_hand), "Turn report.docx into a PDF"), Err("not ported yet: the Office Hand's line without the computer's details".into()));
    let mut sort_hand = run_hand.clone();
    sort_hand["hands"]["sort"] = serde_json::json!({ "on": true });
    assert_eq!(run(&env(sort_hand), "Hello Bob"), Ok(1));
    let mut free = run_hand;
    free["hands"]["free"] = Value::Bool(true);
    assert_eq!(run(&env(free), "Hello Bob"), Ok(1));
    // The job slots run (the Coding slot set by the first-run setup no longer stops every turn), and so does Seeing
    // pictures.
    let mut slots = cfg.clone();
    slots["models"] = serde_json::json!({ "bob": "qwen3.6:27b", "tinker": "qwen3-coder:30b", "reviewer": "qwen3.6:35b", "ledger": "a", "scout": "b", "painter": "c", "housekeeping": "d" });
    assert_eq!(run(&env(slots.clone()), "Hello Bob"), Ok(1));
    slots["models"]["eyes"] = Value::from("gemma4:e4b");
    assert_eq!(run(&env(slots), "Hello Bob"), Ok(1));
    // Slice 3 (turn setup): every brain slot runs, a brain file's own length is fitted, and the loop helpers and
    // thinking on every step can be switched off.
    let mut others = cfg.clone();
    others["models"] = serde_json::json!({ "bob": "qwen3.6:27b", "image": "flux", "small": "gemma4:e4b", "embed": "e", "speech": "k", "phone": "p" });
    others["toolHelp"] = Value::Bool(false);
    others["stepThinking"] = Value::Bool(false);
    others["loopHelpOn"] = serde_json::json!(["think"]);
    let mut fitted = env(others);
    fitted.max_ctx = Some(16384);
    assert_eq!(run(&fitted, "Hello Bob"), Ok(1));
    assert_eq!(flow::fit_ctx(&fitted, Some(32768)), Some(16384));
    assert_eq!(flow::fit_ctx(&fitted, Some(8192)), Some(8192));
    assert_eq!(flow::fit_ctx(&fitted, None), None);
    assert_eq!(flow::low_ctx_for(&serde_json::json!({}), "qwen3.6-35b-a3b"), 262144);
    assert_eq!(flow::low_ctx_for(&serde_json::json!({}), "qwen3.6-35b-a3b-q3"), 131072);
    assert_eq!(flow::low_ctx_for(&serde_json::json!({ "sessionCtx": { "normal": 65536 } }), "qwen3.6-35b-a3b"), 65536);
    assert_eq!(flow::low_ctx_for(&serde_json::json!({}), "qwen3.6:27b"), 32768);
    // A Medium step that loads the model first uses the size the load after the job asks for, so it loads once.
    let coder = serde_json::json!({ "models": { "bob": "qwen3.6-35b-a3b" } });
    assert_eq!(flow::first_ctx(&coder, "qwen3.6-35b-a3b", false), flow::session_low_ctx(&coder, "qwen3.6-35b-a3b"));
    assert_eq!(flow::first_ctx(&coder, "qwen3.6-35b-a3b", true), None);
    assert_eq!(flow::first_ctx(&coder, "another", false), None);
    let mut set = coder.clone();
    set["llamacpp"] = serde_json::json!({ "ctx": 16384 });
    assert_eq!(flow::first_ctx(&set, "qwen3.6-35b-a3b", false), None);
    assert_eq!(flow::first_ctx(&serde_json::json!({ "models": { "bob": "qwen3.6:27b" } }), "qwen3.6:27b", false), None);
    // Tool groups matched by meaning (meaning.rs) are added to the turn's groups, no longer refused.
    let mut meaning = env(cfg.clone());
    meaning.meaning_groups = vec!["pictures".into()];
    assert_eq!(run(&meaning, "Hello Bob"), Ok(1));
    let _ = std::fs::remove_dir_all(&root);
}

/// Bob stopped with "more than this brain can hold" once a chat outgrew the brain's memory. Lightsmith leaves the
/// oldest exchanges out in one chunk instead, and keeps that cut for the rest of the turn, so the start of the prompt
/// stays the same from step to step (the engine's prompt cache holds).
#[test]
fn a_chat_bigger_than_its_memory_leaves_old_exchanges_out_in_one_chunk() {
    let root = std::env::temp_dir().join(format!("ls-prompts-fit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let words = "word ".repeat(600);
    let history: Vec<Value> = (0..30).flat_map(|i| [serde_json::json!({ "role": "user", "content": format!("Question {i}: {words}") }), serde_json::json!({ "role": "assistant", "content": format!("Answer {i}: {words}") })]).collect();
    let replies = [serde_json::json!({ "tool_calls": [{ "id": "call_board", "name": "notice_board", "arguments": { "action": "read" } }] }), serde_json::json!({ "content": "Still the bike." })];
    let results = vec![serde_json::json!({ "role": "tool", "tool_call_id": "call_board", "content": "# Notice board\n\n## Main quest\n- [ ] Fix the bike" })];
    let mut script = Script { replies: &replies, next: 0, results };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let (sent, _) = flow::replay(&env, history, "What is on my board?", "low", &mut script, &mut clock).expect("the turn runs");
    assert_eq!(sent.len(), 2);
    let first = |b: &Value| b["messages"][1]["content"].as_str().unwrap_or("").chars().take(12).collect::<String>();
    assert_ne!(first(&sent[0]), "Question 0: ", "the oldest exchanges are left out");
    assert!(first(&sent[0]).starts_with("Question "), "the chat starts with an ask");
    assert_eq!(first(&sent[0]), first(&sent[1]), "the same cut at every step");
    let size = |b: &Value| b.to_string().len() / 3;
    assert!(size(&sent[1]) < 32768 * 3 / 4, "{} tokens sent", size(&sent[1]));
    let _ = std::fs::remove_dir_all(&root);
}

/// A turn bigger than the memory on its own: its older tool results are set aside, the latest kept; a message bigger
/// than the memory stops the turn with what to do.
#[test]
fn a_turn_too_big_for_its_memory_sets_old_results_aside() {
    let root = std::env::temp_dir().join(format!("ls-prompts-aside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let (a, b) = ("alpha ".repeat(7000), "bravo ".repeat(7000));
    let replies = [
        serde_json::json!({ "tool_calls": [{ "id": "call_a", "name": "notice_board", "arguments": { "action": "read" } }] }),
        serde_json::json!({ "tool_calls": [{ "id": "call_b", "name": "list_folder", "arguments": { "path": "/home/sam" } }] }),
        serde_json::json!({ "content": "Done." }),
    ];
    let results = vec![serde_json::json!({ "role": "tool", "tool_call_id": "call_a", "content": a }), serde_json::json!({ "role": "tool", "tool_call_id": "call_b", "content": b })];
    let mut script = Script { replies: &replies, next: 0, results };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let (sent, _) = flow::replay(&env, Vec::new(), "Check my board.", "low", &mut script, &mut clock).expect("the turn runs");
    let last = sent.last().expect("sent").to_string();
    assert!(last.contains("set aside to fit the chat memory"), "the older result is set aside");
    assert!(!last.contains("alpha alpha"));
    assert!(last.contains("bravo bravo"), "the latest result stays");
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let replies = [serde_json::json!({ "tool_calls": [{ "id": "call_a", "name": "notice_board", "arguments": { "action": "read" } }] })];
    let mut script = Script { replies: &replies, next: 0, results: vec![serde_json::json!({ "role": "tool", "tool_call_id": "call_a", "content": "huge ".repeat(30000) })] };
    let err = flow::replay(&env, Vec::new(), "Read my board.", "low", &mut script, &mut clock).map(|_| ()).unwrap_err().to_string();
    assert!(err.starts_with("This request needs more chat memory than the Size setting gives (32768 tokens)"), "{err}");
    let _ = std::fs::remove_dir_all(&root);
}

/// Size (sessionCtx.normal) is the chat memory a Low message loads the brain with; unset, Node's 32768 stands.
#[test]
fn size_sets_the_memory_a_low_message_asks_for() {
    let root = std::env::temp_dir().join(format!("ls-prompts-size-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let run = |cfg: Value| {
        let env = Env { cfg, home: home.clone(), os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
        let mut script = Script { replies: &[], next: 0, results: Vec::new() };
        let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
        let (sent, _) = flow::replay(&env, Vec::new(), "Hello Bob", "low", &mut script, &mut clock).expect("the turn runs");
        sent[0]["max_tokens"].clone()
    };
    assert_eq!(run(cfg.clone()), serde_json::json!(32768));
    let mut sized = cfg.clone();
    sized["sessionCtx"] = serde_json::json!({ "normal": 65536 });
    assert_eq!(run(sized), serde_json::json!(65536));
    let _ = std::fs::remove_dir_all(&root);
}

/// A small memory where the system prompt and tools take most of it (8K, found on the desktop Dec 7): a trim keeps the
/// recent exchanges that fit in what is left, never the whole history, and the request still fits.
#[test]
fn a_small_memory_keeps_the_recent_exchanges_that_fit() {
    let root = std::env::temp_dir().join(format!("ls-prompts-small-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" }, "sessionCtx": { "normal": 8192 } } });
    let (cfg, home) = home_for(&case, &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let words = "word ".repeat(60); // about 100 tokens a message
    let history: Vec<Value> = (0..20).flat_map(|i| [serde_json::json!({ "role": "user", "content": format!("Question {i}: {words}") }), serde_json::json!({ "role": "assistant", "content": format!("Answer {i}: {words}") })]).collect();
    let mut script = Script { replies: &[], next: 0, results: Vec::new() };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let (sent, _) = flow::replay(&env, history, "What did I ask last?", "low", &mut script, &mut clock).expect("the turn runs");
    let msgs = sent[0]["messages"].as_array().cloned().unwrap_or_default();
    let kept = msgs.iter().filter(|m| m["content"].as_str().is_some_and(|c| c.starts_with("Question ") || c.starts_with("Answer "))).count();
    assert!(kept >= 4, "kept {kept} old messages");
    assert!(kept < 40, "some old messages left");
    assert!(msgs.iter().any(|m| m["content"].as_str().is_some_and(|c| c.starts_with("Answer 19:"))), "the latest exchange stays");
    assert!(sent[0].to_string().len() / 3 < 8192 * 3 / 4, "the request fits");
    let _ = std::fs::remove_dir_all(&root);
}

/// Skills (Lightsmith's own, off by default). With them on: the system prompt is the same as with them off (the start
/// of the prompt and the engine's cache hold), the chat's own skill rides in the turn note, use_skill is the last tool
/// and its answer comes back as a tool result, and "/name" adds the skill as a hidden note after the message. The
/// reviewer's skill goes at the end of its job. Off, nothing changes (every recorded case above runs with them off).
#[test]
fn skills_load_by_job_by_the_models_pick_and_by_slash_name_without_touching_the_system_prompt() {
    use lightsmith_brain::skills;
    let root = std::env::temp_dir().join(format!("ls-prompts-skills-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let env = |cfg: Value| Env { cfg, home: home.clone(), os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let mut on = cfg.clone();
    on["skills"] = Value::Bool(true);
    let answer = skills::tool_answer(&home, "physics").unwrap();
    let run = |cfg: &Value, text: &str, effort: &str, replies: &[Value], results: Vec<Value>| {
        let mut script = Script { replies, next: 0, results };
        let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
        flow::replay(&env(cfg.clone()), Vec::new(), text, effort, &mut script, &mut clock).expect("the turn runs").0
    };
    let replies = [serde_json::json!({ "tool_calls": [{ "id": "call_skill", "name": "use_skill", "arguments": { "name": "physics" } }] }), serde_json::json!({ "content": "About 9.8 m/s^2." })];
    let results = vec![serde_json::json!({ "role": "tool", "tool_call_id": "call_skill", "tool_name": "use_skill", "content": answer })];
    let sent = run(&on, "How fast does a dropped ball speed up?", "low", &replies, results);
    let off = run(&cfg, "How fast does a dropped ball speed up?", "low", &[serde_json::json!({ "content": "About 9.8 m/s^2." })], Vec::new());
    assert_eq!(sent.len(), 2);
    let msgs = |b: &Value| b["messages"].as_array().unwrap().clone();
    assert_eq!(msgs(&sent[0])[0], msgs(&off[0])[0], "the system prompt is the same with skills on");
    assert_eq!(msgs(&sent[0])[0], msgs(&sent[1])[0]);
    let note = msgs(&sent[0])[1]["content"].as_str().unwrap().to_string();
    assert!(note.starts_with("Current date and time for Sam:") && note.contains("\n\nHow to work on this job (skill: Chat):\n- Do the job"), "{note}");
    let tools = sent[0]["tools"].as_array().unwrap();
    assert_eq!(tools.last().unwrap()["function"]["name"], "use_skill");
    assert!(!off[0]["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == "use_skill"), "no use_skill while off");
    assert_eq!(sent[0]["tools"], sent[1]["tools"], "the tool list stays the same from step to step");
    let last = msgs(&sent[1]).last().unwrap().clone();
    assert_eq!(last["role"], "tool");
    assert!(last["content"].as_str().unwrap().starts_with("Skill \"Physics\" loaded."), "{last}");

    // "/math": the skill as a hidden note right after the message.
    let sent = run(&on, "/math prove there are infinitely many primes", "low", &[serde_json::json!({ "content": "Suppose there are finitely many." })], Vec::new());
    let m = msgs(&sent[0]);
    let at = m.iter().rposition(|x| x["role"] == "user").unwrap();
    assert_eq!(m[at]["content"], "/math prove there are infinitely many primes");
    assert!(m[at + 1]["role"] == "system" && m[at + 1]["content"].as_str().unwrap().starts_with("The user typed /math, which loads the skill \"Math and Lean proofs\""), "{}", m[at + 1]);
    let sent = run(&cfg, "/math prove there are infinitely many primes", "low", &[serde_json::json!({ "content": "Suppose there are finitely many." })], Vec::new());
    assert_eq!(msgs(&sent[0]).last().unwrap()["role"], "user", "off: no note");

    // High: the reviewer copy's job ends with its skill.
    let draft = "Here is the plan. ".repeat(15);
    let replies = [serde_json::json!({ "content": draft }), serde_json::json!({ "content": "Looks right." })];
    let sent = run(&on, "Plan my week of study", "high", &replies, Vec::new());
    assert_eq!(sent.len(), 2, "the draft, then the review");
    let job = sent[1]["messages"][1]["content"].as_str().unwrap();
    assert!(job.contains("## The job\n") && job.ends_with(&skills::job_note(&on, &home, "reviewer")), "{job}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A seeded file given as { "hex": "..." }: its bytes (record.mjs writes them as they are).
fn hex_file(body: &Value) -> Option<Vec<u8>> {
    let o = body.as_object().filter(|o| o.len() == 1)?;
    let h = o.get("hex")?.as_str()?;
    Some((0..h.len() / 2).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap()).collect())
}

/// Effort on one brain (High): a fresh home with the given replies; the requests and the job's chat.
fn solo_high(replies: &[Value], tag: &str) -> (Vec<Value>, Vec<Value>) {
    let root = std::env::temp_dir().join(format!("ls-prompts-done-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "soloEffort": true, "models": { "bob": "qwen3.6:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let mut script = Script { replies, next: 0, results: Vec::new() };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let out = flow::replay(&env, Vec::new(), "What is a good name for a cat?", "high", &mut script, &mut clock).expect("the turn runs");
    let _ = std::fs::remove_dir_all(&root);
    out
}

fn minutes(msgs: &[Value]) -> String {
    msgs.iter().rev().find(|m| m["moot"] == "minutes").and_then(|m| m["content"].as_str()).unwrap_or("").to_string()
}

const CAT: &str = "Biscuit is a good pick: it is short, easy to call across a room, and it suits a cat of any colour.";

/// No count of reviews (Bob #501): High keeps reviewing and improving until the review says it looks right.
#[test]
fn high_effort_reviews_until_it_looks_right() {
    let replies = [
        serde_json::json!({ "content": CAT }),
        serde_json::json!({ "content": "Improve it: give more names." }),
        serde_json::json!({ "content": format!("{CAT} Pepper and Miso are good too.") }),
        serde_json::json!({ "content": "Improve it: say why Pepper suits a cat." }),
        serde_json::json!({ "content": "Another round: yes\nThe reason is missing." }),
        serde_json::json!({ "content": format!("{CAT} Pepper suits a lively cat, and Miso a small one.") }),
        serde_json::json!({ "content": "Looks right. Every name has a reason." }),
    ];
    let (sent, msgs) = solo_high(&replies, "ok");
    assert_eq!(sent.len(), 7, "three reviews, one judgement and two improvements after the job");
    let m = minutes(&msgs);
    assert!(m.contains("review 3: looks right"), "{m}");
    assert!(m.ends_with("Result: checked, nothing open."), "{m}");
}

/// From the second review on, the model judges whether another round would help; a plain "no" settles it, said so.
#[test]
fn high_effort_settles_when_the_model_judges_another_round_wont_help() {
    let replies = [
        serde_json::json!({ "content": CAT }),
        serde_json::json!({ "content": "Improve it: give more names." }),
        serde_json::json!({ "content": format!("{CAT} Pepper and Miso are good too.") }),
        serde_json::json!({ "content": "Improve it: a comma could go after Pepper." }),
        serde_json::json!({ "content": "Another round: no. Only a matter of taste is left." }),
    ];
    let (sent, msgs) = solo_high(&replies, "settled");
    assert_eq!(sent.len(), 5);
    assert!(msgs.iter().any(|m| m["moot"] == "check" && m["content"].as_str().is_some_and(|c| c.starts_with("**Stopped here: I judged another round wouldn't improve it.** Only a matter of taste is left."))));
    assert!(minutes(&msgs).contains("Result: improved until another round wouldn't help; the small points left are above."));
}

/// A round that comes back exactly as an earlier one gets one change of tactic; a repeat right after it stops the loop
/// plainly (stuck), and the turn still ends with an answer and its minutes.
#[test]
fn high_effort_stops_plainly_when_stuck() {
    // The script runs out after the job: every later reply is "All done.", so the rounds repeat.
    let (sent, msgs) = solo_high(&[serde_json::json!({ "content": CAT })], "stuck");
    let said = |p: &str| sent.iter().any(|b| b.to_string().contains(p));
    assert!(said("Your last round changed nothing"), "a different approach is asked for first");
    assert!(msgs.iter().any(|m| m["moot"] == "check" && m["content"].as_str().is_some_and(|c| c.starts_with("**Stopped: stuck.**"))));
    assert!(minutes(&msgs).contains("Result: stuck, not finished (the open points are above)."));
    assert!(sent.len() < 20, "{} requests", sent.len());
}

/// A helper's steps have no count (Bob PR 513), so a helper asking for the same call three times with nothing changed
/// in between gets the first result back the second time and stops the third time, saying so.
#[test]
fn a_helper_asking_the_same_thing_three_times_stops_plainly() {
    let root = std::env::temp_dir().join(format!("ls-prompts-hat-repeat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "gemma4:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let read = |id: &str| serde_json::json!({ "tool_calls": [{ "id": id, "name": "read_file", "arguments": { "path": "/home/sam/app.js" } }] });
    let replies = [
        serde_json::json!({ "tool_calls": [{ "id": "call_h", "name": "ask_specialist", "arguments": { "hat": "tinker", "task": "Find the bug in /home/sam/app.js." } }] }),
        read("call_1"),
        read("call_2"),
        read("call_3"),
        serde_json::json!({ "content": "Never asked for." }),
    ];
    let results = vec![serde_json::json!({ "role": "tool", "tool_call_id": "call_1", "content": "function add(a, b) { return a - b; }" })];
    let mut script = Script { replies: &replies, next: 0, results };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let (sent, _) = flow::replay(&env, Vec::new(), "Why is add() wrong in /home/sam/app.js?", "low", &mut script, &mut clock).expect("the turn runs");
    assert_eq!(sent.len(), 4, "the helper stops after its third identical call");
    assert!(sent[3].to_string().contains("(Not done again: that exact call already ran this turn. Its result: function add(a, b)"), "the second call gets the first result back");
    let _ = std::fs::remove_dir_all(&root);
}

/// A turn on settings of its own, with the replies and tool results given.
fn scripted(settings: Value, text: &str, effort: &str, replies: &[Value], results: Vec<Value>, tag: &str) -> (Vec<Value>, Vec<Value>) {
    let root = std::env::temp_dir().join(format!("ls-prompts-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (cfg, home) = home_for(&serde_json::json!({ "settings": settings }), &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let mut script = Script { replies, next: 0, results };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let out = flow::replay(&env, Vec::new(), text, effort, &mut script, &mut clock).expect("the turn runs");
    let _ = std::fs::remove_dir_all(&root);
    out
}

fn write_call(id: &str) -> Value {
    serde_json::json!({ "tool_calls": [{ "id": id, "name": "write_file", "arguments": { "path": "/home/sam/add.js", "content": id } }] })
}
fn saved(id: &str) -> Value {
    serde_json::json!({ "role": "tool", "tool_call_id": id, "content": "Saved /home/sam/add.js." })
}
fn efforts(sent: &[Value]) -> Vec<String> {
    sent.iter().map(|b| b["reasoning_effort"].as_str().unwrap_or("none").to_string()).collect()
}
fn on_qwen4() -> Value {
    serde_json::json!({ "userName": "Sam", "models": { "bob": "qwen4-35b-a3b" } })
}

/// The owner's Effort table (Dec 14 2026), as the requests carry it: a job that uses a tool, at each level.
#[test]
fn each_effort_level_thinks_by_its_table() {
    let ask = "Write an add function to /home/sam/add.js.";
    let done = serde_json::json!({ "content": "I wrote add.js with an add function in it." });
    let ok = serde_json::json!({ "content": "Looks right." });
    let job = [write_call("call_1"), done.clone(), ok.clone()];
    let of = |effort: &str| efforts(&scripted(on_qwen4(), ask, effort, &job, vec![saved("call_1")], &format!("table-{effort}")).0);
    assert_eq!(of("low"), ["off", "off"]);
    assert_eq!(of("medium"), ["low", "off"]);
    assert_eq!(of("high"), ["high", "low", "high"], "plan, do, review");
    assert_eq!(of("extreme"), ["xhigh", "high", "high"], "plan, do, review");
    // "Think to plan and review, not on each step" off: the doing steps think as hard as the plan.
    let mut every = on_qwen4();
    every["stepThinking"] = Value::Bool(false);
    assert_eq!(efforts(&scripted(every, ask, "high", &job, vec![saved("call_1")], "table-every").0), ["high", "high", "high"]);
}

/// Bob, Dec 14 and 15: changed code is reviewed, fixed and reviewed again until the review is happy, at High too.
#[test]
fn high_effort_code_is_fixed_until_the_review_is_happy() {
    let say = |t: &str| serde_json::json!({ "content": t });
    let replies = [
        write_call("call_1"),
        say("I wrote add.js with an add function in it."),
        say("Needs fixes:\n1. It subtracts."),
        write_call("call_2"),
        say("It adds now."),
        say("Needs fixes:\n1. It has no test."),
        say("Another round: yes\nA test is missing."),
        write_call("call_3"),
        say("There is a test now."),
        say("Looks right."),
    ];
    let (sent, msgs) = scripted(on_qwen4(), "Write an add function to /home/sam/add.js.", "high", &replies, vec![saved("call_1"), saved("call_2"), saved("call_3")], "moot-loop");
    assert_eq!(efforts(&sent), ["high", "low", "high", "low", "low", "high", "high", "low", "low", "high"], "plan, do, review, fix, fix, review, judge, fix, fix, review");
    let m = minutes(&msgs);
    assert!(m.ends_with("Result: checked, nothing open."), "{m}");
}

#[test]
fn high_effort_code_stops_when_another_round_wont_help() {
    let say = |t: &str| serde_json::json!({ "content": t });
    let replies = [
        write_call("call_1"),
        say("I wrote add.js with an add function in it."),
        say("Needs fixes:\n1. It subtracts."),
        write_call("call_2"),
        say("It adds now."),
        say("Needs fixes:\n1. The name could be longer."),
        say("**Another round:** no\nOnly taste is left."),
    ];
    let (sent, msgs) = scripted(on_qwen4(), "Write an add function to /home/sam/add.js.", "high", &replies, vec![saved("call_1"), saved("call_2")], "moot-settled");
    assert_eq!(sent.len(), 7);
    let m = minutes(&msgs);
    assert!(m.contains("settled: another round wouldn't help"), "{m}");
    assert!(m.ends_with("the review's small points left are above."), "{m}");
}

/// The same review and the same fix three times over, a different way asked for in between.
#[test]
fn high_effort_code_stops_plainly_when_stuck() {
    let say = |t: &str| serde_json::json!({ "content": t });
    let bad = say("Needs fixes:\n1. It subtracts.");
    let fix = say("I couldn't change it.");
    let replies = [write_call("call_1"), say("I wrote add.js with an add function in it."), bad.clone(), fix.clone(), bad.clone(), say("Another round: yes"), fix.clone(), bad.clone(), fix.clone(), bad.clone(), say("never asked for")];
    let (sent, msgs) = scripted(on_qwen4(), "Write an add function to /home/sam/add.js.", "high", &replies, vec![saved("call_1")], "moot-stuck");
    assert_eq!(sent.len(), 10);
    assert!(sent[8].to_string().contains("Your last round changed nothing"), "the third fix is asked for a different way");
    let m = minutes(&msgs);
    assert!(m.ends_with("Result: stuck, not finished. The review's points above are still open."), "{m}");
}

/// Borrow a brain set to Always: no other computer can lend yet, so the reply is worked out here (Node does the same
/// when no lender answers) instead of the turn being refused.
#[test]
fn a_reply_that_would_be_borrowed_is_answered_here() {
    let root = std::env::temp_dir().join(format!("ls-prompts-borrow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" }, "share": { "borrow": { "on": true, "bobs": [{ "address": "a" }], "when": "always" } } } });
    let (cfg, home) = home_for(&case, &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let replies = [serde_json::json!({ "content": "Hello." })];
    let mut script = Script { replies: &replies, next: 0, results: Vec::new() };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let (sent, msgs) = flow::replay(&env, Vec::new(), "Hi", "low", &mut script, &mut clock).expect("the turn runs here");
    assert_eq!(sent.len(), 1);
    assert_eq!(msgs.last().unwrap()["content"], "Hello.");
    let _ = std::fs::remove_dir_all(&root);
}

/// One scripted browser turn: each round's calls, each with its result, then "Done.". Returns every request sent.
fn browser_rounds(rounds: &[Vec<(&str, Value, String)>], tag: &str) -> Vec<Value> {
    let root = std::env::temp_dir().join(format!("ls-prompts-browser-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" }, "hands": { "enabled": true, "free": true, "browser": { "on": true } } } });
    let (cfg, home) = home_for(&case, &root);
    let env = Env { cfg, home, os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
    let mut replies = Vec::new();
    let mut tool_results = Vec::new();
    for (r, calls) in rounds.iter().enumerate() {
        let tc: Vec<Value> = calls.iter().enumerate().map(|(i, (name, args, _))| serde_json::json!({ "id": format!("call_{r}_{i}"), "name": name, "arguments": args })).collect();
        for (i, (_, _, text)) in calls.iter().enumerate() {
            tool_results.push(serde_json::json!({ "role": "tool", "tool_call_id": format!("call_{r}_{i}"), "content": text }));
        }
        replies.push(serde_json::json!({ "tool_calls": tc }));
    }
    replies.push(serde_json::json!({ "content": "Done." }));
    let mut script = Script { replies: &replies, next: 0, results: tool_results };
    let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into(), offset: None };
    let (sent, _) = flow::replay(&env, Vec::new(), "Close all my tickets on the help desk.", "low", &mut script, &mut clock).expect("the turn runs");
    let _ = std::fs::remove_dir_all(&root);
    sent
}

/// Models issue 186: a browser job pages through a list (Next, read, Next) and goes back to the same list for each
/// ticket. Neither is a repeat: the same click after a read runs again, a page still loading is read twice, and the
/// tools stay. A form filled in again with only results already seen counts as progress for a few rounds, then the
/// "nothing new" guard still ends it.
#[test]
fn browser_jobs_go_back_to_the_same_page_without_the_repeat_guard_stopping_them() {
    let read = |page: &str| ("browser_read", serde_json::json!({}), format!("Page: \"Tickets\" (desk.example)\n{page}\n3. button \"Next\""));
    let act = |args: Value, did: &str| ("browser_act", args, format!("Done: {did}. Now at \"Tickets\" (desk.example): https://desk.example/list."));
    let next = || act(serde_json::json!({ "action": "click", "n": 3 }), "clicked \"Next\"");
    let open = |n: u32| act(serde_json::json!({ "action": "click", "n": n }), "clicked \"Ticket\"");
    let rounds = vec![
        vec![read("Loading...")],
        vec![read("Loading...")],
        vec![read("1. link \"Ticket 1\" (open)")],
        vec![open(1)],
        vec![read("Ticket 1 is closed.")],
        vec![read("1. link \"Ticket 1\" (open)")],
        vec![next()],
        vec![read("2. link \"Ticket 2\" (open)")],
        vec![next()],
        vec![read("4. link \"Ticket 4\" (open)")],
    ];
    let sent = browser_rounds(&rounds, "pages");
    let all = sent.iter().map(Value::to_string).collect::<String>();
    assert!(!all.contains("Not done again"), "a step after a read runs again");
    assert!(!all.contains("I already had") && !all.contains("Not run"), "going back to a page isn't a repeat");
    assert!(sent.last().unwrap()["tools"].as_array().is_some_and(|t| !t.is_empty()), "the tools stay");
    assert_eq!(sent.len(), rounds.len() + 1);

    // The same five-step form, round after round, with the results already seen: a few rounds, then it ends.
    let form = || vec![read("Something went wrong, please try again."), act(serde_json::json!({ "action": "type", "n": 2, "text": "Closed" }), "typed"), read("Something went wrong, please try again."), act(serde_json::json!({ "action": "type", "n": 4, "text": "Done" }), "typed"), act(serde_json::json!({ "action": "click", "n": 5 }), "clicked \"Save\"")];
    let rounds: Vec<_> = (0..20).map(|_| form()).collect();
    let sent = browser_rounds(&rounds, "form");
    let at = sent.iter().position(|b| b.to_string().contains("found nothing new")).expect("the guard still ends a loop");
    assert_eq!(at, 1 + 5 + 5, "first round new, 5 rounds allowed, then 5 with nothing new");
}
