// The chat agent loop (PORT.md step 3), first slice: the requests Bob sends to his model server.
//
// Given a chat's history, Bob's settings and an Effort, this builds the same /v1/chat/completions bodies Bob's Node
// brain sends (brain-run-on.js runOn, brain-hats.js wearHat, llamacpp.js post), byte for byte, step by step through a
// turn: the system prompt, the turn note, the tool list, the sampling, the thinking switch and the reply limit.
// tests/prompts.rs replays recorded turns (tests/prompts/record.mjs, against Bob's real brain) and compares bytes.
//
// Nothing here runs a tool, talks to a server or writes a file. What the builder needs to know about the computer and
// the moment (the clock, the memory, what is set up) comes in through `Env`, so tests never read the real computer.
// Settings this slice has not ported yet are refused with `Unsupported` (naming the setting) rather than guessed: a
// request that is not byte for byte Node's would throw away the engine's prompt cache, or worse, say something else.
// MAP.md maps the Node code, the step sequence per Effort, and what is left for the loop.

pub mod bigint;
pub mod calc;
pub mod compare;
pub mod data;
pub mod doc_text;
pub mod facts;
pub mod file_tools;
pub mod flow;
pub mod guards;
pub mod chats;
pub mod handoff;
pub mod files_hand;
pub mod office_hand;
pub mod hands_run;
pub mod hats;
pub mod house;
pub mod job_helps;
pub mod jsre;
pub mod lab_tools;
pub mod live;
pub mod prompt;
pub mod remote;
pub mod request;
pub mod run_code;
pub mod run_tools;
pub mod speed;
pub mod self_help;
pub mod setup_offer;
pub mod stop_words;
pub mod stream;
pub mod together;
pub mod text_calls;
pub mod tools;
pub mod turn_changes;
pub mod web;
pub mod words;

use crate::Home;
use serde_json::Value;
use std::fmt;

/// A setting or situation whose prompt this slice doesn't build yet. The text names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Unsupported(pub String);

/// Marks an `Unsupported` that is a plain stop for the person to act on, not a gap in the port.
const PLAIN: char = '\u{1}';

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.strip_prefix(PLAIN) {
            Some(text) => f.write_str(text),
            None => write!(f, "not ported yet: {}", self.0),
        }
    }
}

pub type Built<T> = Result<T, Unsupported>;

pub(crate) fn unsupported<T>(why: impl Into<String>) -> Built<T> {
    Err(Unsupported(why.into()))
}

/// The turn stops with `text` as its error, word for word: something the person can change, such as the Size setting.
pub(crate) fn stop_plainly<T>(text: impl Into<String>) -> Built<T> {
    Err(Unsupported(format!("{PLAIN}{}", text.into())))
}

/// The computer, as Bob's prompts name it (hands-settings.js handsOs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Win,
    Mac,
    Linux,
}

impl Os {
    /// From Node's process.platform (or BOB_PLATFORM): win32, darwin, anything else is Linux.
    pub fn from_platform(p: &str) -> Os {
        match p {
            "win32" | "win" => Os::Win,
            "darwin" | "mac" => Os::Mac,
            _ => Os::Linux,
        }
    }
    /// computerWord.
    pub fn computer_word(self) -> &'static str {
        match self {
            Os::Win => "Windows PC",
            Os::Mac => "Mac",
            Os::Linux => "Linux computer",
        }
    }
}

/// What Bob can do on this computer right now (capabilities.js). Read by the caller from the disk; all false on a
/// fresh home.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Can {
    pub hearing: bool,
    pub pictures: bool,
    pub video: bool,
    pub edits: bool,
    pub voice: bool,
    pub music: bool,
    pub sfx: bool,
    pub workshop: bool,
}

/// Everything about the computer and the moment that goes into a request. The caller reads these (the real computer
/// in the app, fixed values in tests); the builder never does.
#[derive(Debug, Clone)]
pub struct Env {
    /// Bob's settings as Node holds them (Brain::cfg).
    pub cfg: Value,
    pub home: Home,
    pub os: Os,
    /// os.homedir(): the tools name it ({{HOME}}).
    pub home_dir: String,
    /// os.totalmem() and the free memory (platform.js freeMemNow), in bytes, for the "Right now" line.
    pub ram_total: u64,
    pub ram_free: u64,
    pub can: Can,
    /// The brain file's own context length (engine.maxCtx), when the file says.
    pub max_ctx: Option<u64>,
    /// Tool groups the Memory model matched to the message by meaning (brain-prompting.js meaningGroups), when that
    /// model is in use. Empty otherwise.
    pub meaning_groups: Vec<String>,
    /// What brain-chats.js recall adds under the turn note (the chat's summary, remembered topics), when anything.
    pub recalled: String,
    /// The computer, for what reads it beyond the lines above (offer_setup's download card: the model shop's list
    /// and the hardware). None where a caller has no computer to give; such a step answers 501.
    pub machine: Option<crate::Machine>,
}

/// Effort (moot.js cleanEffort): anything else is Low.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Low,
    Medium,
    High,
    Extreme,
}

impl Effort {
    pub fn parse(s: &str) -> Effort {
        match s {
            "medium" => Effort::Medium,
            "high" => Effort::High,
            "extreme" => Effort::Extreme,
            _ => Effort::Low,
        }
    }
    /// Medium and up draft on the big brain (moot.js bigThinker).
    pub fn big(self) -> bool {
        self != Effort::Low
    }
    /// High and Extreme call a moot when Effort on one brain is off (moot.js careful).
    pub fn careful(self) -> bool {
        matches!(self, Effort::High | Effort::Extreme)
    }
}

/// The user's name as the prompts say it: their name, or "the user".
pub(crate) fn who(cfg: &Value) -> String {
    match cfg.get("userName").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "the user".to_string(),
    }
}

/// A setting's value when it is exactly `true` (Node's `=== true`).
pub(crate) fn is_true(cfg: &Value, ptr: &str) -> bool {
    cfg.pointer(ptr) == Some(&Value::Bool(true))
}

/// A setting that is present, not null, not false and not empty (a JS truthy value, roughly).
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        _ => true,
    }
}

/// A Hand other than the ported ones is switched on.
fn hands_run_only_not(cfg: &Value) -> bool {
    tools::data()["hands"].as_object().is_some_and(|h| h.keys().any(|id| !hands_run::PORTED.contains(&id.as_str()) && cfg.pointer(&format!("/hands/{id}/on")) == Some(&Value::Bool(true))))
}

/// Settings whose prompts this slice doesn't build yet. Each is off (or absent) on a default home; a home with one on
/// gets Unsupported naming it, never a request that differs from Node's.
pub fn check_settings(cfg: &Value) -> Built<()> {
    let on = |p: &str| is_true(cfg, p);
    let set = |p: &str| truthy(cfg.pointer(p));
    let rows: &[(bool, &str)] = &[
        (set("/session") && cfg["session"] != "normal", "a session other than Normal"),
        (on("/quickOnCpu"), "Quick answers on CPU"),
        (set("/laptopMode"), "Laptop mode"),
        (on("/brainCtxOn"), "a chat memory size picked for a brain"),
        // Size (sessionCtx) is honoured: sessions other than Normal are refused above, and Normal's size is the chat
        // memory a Low step and the wake load the brain with (flow::low_ctx).
        (set("/sessionBrains"), "session brains (Deep thinking, Quick, Gaming)"),
        (on("/allTools"), "Send all tools"),
        (on("/quickFollowUps"), "Quick follow-ups in long chats"),
        (cfg.get("toolSets") == Some(&Value::Bool(false)) || cfg.get("toolSets").is_some_and(Value::is_object), "tool wording per brain family changed"),
        (on("/toolLearning"), "Tool learning"),
        (set("/houseStyle"), "House style"),
        (set("/defaultProject"), "a main project"),
        (set("/cloudHelpers"), "cloud helpers"),
        (set("/rentals"), "rented brains"),
        // Hands: the Run Hand is ported (hands_run.rs); any other Hand, and the ways of working that change how a
        // command runs or asks, are refused by name until they are.
        (on("/hands/enabled") && hands_run_only_not(cfg), "a Hand other than Files, Run programs and scripts, and Office documents"),
        (on("/hands/enabled") && on("/hands/today"), "Allow this here for today"),
        (on("/hands/enabled") && (on("/noInternet/on") || (on("/hands/strictOffline") && !on("/webSearch"))), "commands kept off the internet (Strict offline commands, No internet)"),
        (on("/workshop/enabled"), "the Advanced workshop"),
        (on("/planFirst"), "Plan before big jobs"),
        (on("/readFirst"), "Read what you were given (facts-first.js readFirst)"),
        (on("/editOwn"), "Edit his own messages"),
        (on("/quickSeesJob"), "Quick brain sees the job"),
        (on("/receipts"), "Receipt tracker"),
        (on("/discord/enabled"), "Discord"),
        (on("/docTools"), "Find in my documents"),
        (on("/parts3d"), "3D parts"),
        (on("/model3d"), "Pictures to 3D models"),
        (on("/howtos"), "Learn how-tos"),
        (on("/selfWork/enabled"), "Work on repositories"),
        // More tools: the switches only change which tools are offered (tools.rs), except these three.
        (self_help::tool_on(cfg, "honestNothing"), "Check \"done\" when nothing was found (honest.js checkRecord's nothing)"),
        (self_help::tool_on(cfg, "forgetMemory"), "Let Bob forget one memory"),
        (self_help::tool_on(cfg, "realXlsx"), "Let Bob save real Excel files"),
        (on("/memoryRecall"), "Relevant memories only"),
        (on("/memoryExpiry"), "Expiring memories"),
        (on("/pinMessages"), "Pin messages"),
        (on("/smartNotes"), "Auto notes"),
        (on("/chatPresets"), "Assistant presets"),
        (set("/quarantine"), "Quarantine"),
        (on("/netReview"), "Review by my other Bobs"),
        (on("/mootBeside"), "Reviewer beside main brain"),
        (on("/share/borrow/on"), "Borrow a brain"),
        (set("/loopHelpOff") || cfg.get("toolHelp") == Some(&Value::Bool(false)), "loop helpers switched off"),
        (set("/loopHelpOn"), "loop helpers switched on for tests"),
        (set("/llamacpp/testSeed"), "a test seed"),
        (set("/llamacpp/sampling") || set("/llamacpp/toolTemp"), "sampling set by hand"),
        (on("/qwenPresets/on"), "Qwen presets set by hand"),
        (set("/llamacpp/templates"), "a chat template picked by hand"),
        (set("/stepCap"), "a test step cap"),
        (set("/sharedGraphics"), "built-in graphics (the engine's memory levers)"),
        (set("/hands/held"), "the Hands kill switch"),
        (cfg.pointer("/llamacpp/sampling") == Some(&Value::Bool(false)), "sampling switched off"),
    ];
    for (ok, what) in rows {
        if *ok {
            return unsupported(*what);
        }
    }
    // Jobs helpers: sources, the confidence line and file:line links are ported; the rest refuse by name when on.
    const HELPS_NOT_PORTED: [(&str, &str); 8] = [
        ("steer", "Steer mid-job"),
        ("softStop", "Stop after this step"),
        ("timeLimit", "Job time limit"),
        ("receipt", "Job receipt"),
        ("runTests", "Run tests after code edits"),
        ("askFirst", "Ask before a vague job"),
        ("rememberNo", "Remember a no"),
        ("lookupCache", "Cache look-ups for an hour"),
    ];
    let helps: Vec<&str> = HELPS_NOT_PORTED.iter().filter(|(k, _)| on(&format!("/jobHelps/{k}"))).map(|(_, name)| *name).collect();
    if !helps.is_empty() {
        return unsupported(format!("Jobs helpers: {}", helps.join(", ")));
    }
    Ok(())
}
