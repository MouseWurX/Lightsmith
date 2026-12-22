// Stop and wait words (Bob's stop-words.js; Settings, Jobs, on unless switched off). A whole short message like
// "stop", "no no", "hold on", "wait 10 minutes" or "go on", sent while a job of yours runs, waits or is paused, is acted
// on by the app at once; nothing goes to the brain. The patterns are Bob's, run as JavaScript reads them (jsre.rs).
// What each word does to the queue is `live::Desk::heed`; this file only reads the words and holds the lines.

use super::jsre;
use crate::js;

/// What a short message means mid-job (stop-words.js readStopWord).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Stop,
    Wrap,
    Pause,
    Delay,
    Alarm,
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word {
    pub kind: Kind,
    /// A delay's time, when one was given.
    pub ms: Option<i64>,
    /// A bare "no".
    pub bare: bool,
}

impl Kind {
    /// The name Node answers with (heard).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Stop => "stop",
            Kind::Wrap => "wrap",
            Kind::Pause => "pause",
            Kind::Delay => "delay",
            Kind::Alarm => "alarm",
            Kind::Resume => "resume",
        }
    }
}

/// stop-words.js stopWordsOn.
pub fn on(cfg: &serde_json::Value) -> bool {
    cfg.get("stopWords") != Some(&serde_json::Value::Bool(false))
}

/// stop-words.js MAX_DELAY_MS: a day at most; longer is a plain pause.
pub const MAX_DELAY_MS: i64 = 24 * 3_600_000;

const NUM: &str = r"(?:\d{1,3}(?:\.\d)?|a|an|one|two|three|four|five|six|seven|eight|nine|ten|fifteen|twenty|thirty|forty|forty-five|fifty|sixty|ninety|a couple(?: of)?|a few|half an?)";
const UNIT: &str = r"(?:s|secs?|seconds?|m|mins?|minutes?|h|hrs?|hours?)";
const LEAD: &str = r"(?:(?:ok(?:ay)?|hey|bob|please|oh|um+|uh+|hmm+|whoa+|woah+|sorry|actually|dude|mate|man)\s+)*";
const TAIL: &str = r"(?:\s+(?:please|now|right now|bob|there|then|thanks|thank you|dude|mate|man|for now|immediately|asap))*";
const BIT: &str = r"(?:a\s+)?(?:sec|second|moment|minute|min|bit|tick|mo)";
const BIT_BARE: &str = r"(?:sec|second|moment|minute|min|bit|tick|mo)";
const STOP_CORE: &[&str] = &[
    r"stop(?:\s+(?:it|that|this|everything|the job|the task|what you(?:'re| are) doing))?",
    r"cancel(?:\s+(?:it|that|this|everything|the job|the task))?",
    r"abort(?:\s+(?:it|that|this|the job|the task))?",
    "halt",
    r"quit(?:\s+it)?",
    "kill it",
    "cut it out",
    r"belay(?:\s+(?:that|it|the job|the task|that order))?",
    "scrap (?:it|that|this)",
    "forget (?:it|that)",
    "never ?mind",
    "nvm",
    r"don'?t(?:\s+do\s+(?:it|that|this))?",
    r"do not(?:\s+do\s+(?:it|that|this))?",
];
const NOS: &str = r"(?:no+|nope|nah)(?:\s+(?:no+|nope|nah))+";
const SWEAR: &str = r"(?:f+u+c+k+(?:s|ing)?|f+\*+k?|f+[-*]+|fk|fck|shit+|crap|damn(?:it)?|bloody hell|hell|heck)";

fn stop_re() -> String {
    let core = STOP_CORE.join("|");
    format!(r"^{LEAD}(?:(?:no+|nope|nah|wait)\s+)*(?:(?:{core})(?:\s+(?:{core}))*|{NOS}|no{{3,}}){TAIL}$")
}
fn wrap_re() -> String {
    format!(r"^{LEAD}(?:(?:that(?:'?s| is) )?enough(?: now| already)?|that(?:'?ll| will) do|wrap (?:it |this |things )?up|stop after this(?: step)?|finish (?:this|that|the) step and stop|you can stop(?: now)?|ok that'?s good){TAIL}$")
}
fn pause_re() -> String {
    let core = format!(r"(?:wait(?:\s+wait)*(?:\s+up)?|pause(?:\s+(?:it|that|this|the job|the task))?|hold(?:\s+(?:on|up|it|that|off|the job|everything))?(?:\s+(?:on|up))?|hang on|freeze|stand ?by|one {BIT_BARE}|just a {BIT_BARE}|give me a {BIT_BARE}|gimme a {BIT_BARE}|sec|one sec|a sec)");
    format!(r"^{LEAD}{core}(?:\s+(?:a\s+)?{BIT})?(?:\s+(?:for\s+(?:now|a\s+bit|a\s+sec(?:ond)?|a\s+moment|a\s+minute)))?{TAIL}$")
}
fn delay_re() -> String {
    format!(r"^{LEAD}(?:delay(?:\s+(?:it|that|this|the job|the task))?|(?:do (?:it|that|this) )?later|not (?:now|yet|right now)|maybe later|come back to (?:it|this|that) later|put (?:it|this|that) on hold|park (?:it|this|that)){TAIL}$")
}
fn timed_re() -> String {
    format!(r"^{LEAD}(?:wait|pause|hold(?:\s+(?:on|off|it))?|hang on|delay(?:\s+(?:it|that|this))?|give me|gimme|do (?:it|that|this) in|try again in|come back in|in)(?:\s+for)?\s+({NUM})\s*({UNIT}){TAIL}$")
}
fn resume_re() -> String {
    format!(r"^{LEAD}(?:(?:ok(?:ay)?|yes|yeah|yep|fine|alright|right|sorry|it'?s (?:ok|okay|fine)|all good|false alarm|my bad),?\s+)*(?:go(?:\s+on)?|go ahead|carry on|continue|keep going|resume|unpause|proceed|as you were|back to (?:it|work)|you can (?:go on|continue|carry on|keep going)|start (?:it )?again|you(?:'ve)? got it|go for it|do it|all yours){TAIL}$")
}
fn alarm_re() -> String {
    format!(r"^{LEAD}(?:(?:what|wth|wtf|why|whoa|woah|oh no|no)[\s,]+)*(?:what (?:are|r) (?:you|u) doing|wh?at (?:the|da) {SWEAR}(?:\s+(?:are you doing|is (?:this|that)|was that|just happened))?|wtf+(?:\s+(?:are you doing|is (?:this|that)|was that))?|wth|why (?:are|r) (?:you|u) doing (?:that|this)|why did (?:you|u) do (?:that|this)|what did (?:you|u) (?:just )?do|what was that|oh no+|oh (?:my god|god|{SWEAR})|omg|{SWEAR}(?:\s+{SWEAR})*){TAIL}$")
}

/// stop-words.js plainWords: lower case, plain quotes, no emoji or end marks, one space between words.
pub fn plain_words(text: &str) -> String {
    let t = text.to_lowercase();
    let t = jsre::replace("[‘’ʼ`]", "g", &t, "'");
    let t = jsre::replace("[“”\"]", "g", &t, "");
    let t = jsre::replace(r"[^\p{L}\p{N}'*\-\s.,!?]", "gu", &t, " ");
    let t = jsre::replace(r"[.,!?]+", "g", &t, " ");
    let t = jsre::replace(r"\s+", "g", &t, " ");
    js::trim(&t).to_string()
}

fn number_word(n: &str) -> Option<f64> {
    Some(match n {
        "a" | "an" | "one" => 1.0,
        "two" | "a couple" | "a couple of" => 2.0,
        "three" | "a few" => 3.0,
        "four" => 4.0,
        "five" => 5.0,
        "six" => 6.0,
        "seven" => 7.0,
        "eight" => 8.0,
        "nine" => 9.0,
        "ten" => 10.0,
        "fifteen" => 15.0,
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "forty-five" => 45.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        "ninety" => 90.0,
        "half a" | "half an" => 0.5,
        _ => return None,
    })
}

/// stop-words.js durationMs.
fn duration_ms(num: &str, unit: &str) -> i64 {
    let n = if num.starts_with(|c: char| c.is_ascii_digit()) {
        num.parse::<f64>().unwrap_or(0.0)
    } else {
        number_word(num).or_else(|| number_word(&jsre::replace(r"\s+of$", "", num, ""))).unwrap_or(1.0)
    };
    let per = match unit.chars().next() {
        Some('s') => 1e3,
        Some('h') => 3600e3,
        _ => 60e3,
    };
    js::round(n * per) as i64
}

/// stop-words.js readStopWord: what a short message means mid-job, or None for a normal message. `asking`: an OK card
/// or a question waits for the user's answer (a bare "no" is left to answer it).
pub fn read(text: &str, asking: bool) -> Option<Word> {
    let raw = text;
    if js::trim(raw).is_empty() || js::len16(raw) > 80 || js::trim(raw).contains('\n') {
        return None;
    }
    let t = plain_words(raw);
    if t.is_empty() || t.split(' ').count() > 9 {
        return None;
    }
    let w = |kind| Some(Word { kind, ms: None, bare: false });
    if jsre::test("^(?:no+|nope|nah)$", "", &t) {
        return if asking { None } else { Some(Word { kind: Kind::Stop, ms: None, bare: true }) };
    }
    if asking && jsre::test(r"^(?:no+|nope|nah)(?:\s+(?:no+|nope|nah))*$", "", &t) {
        return None;
    }
    if let Some(m) = jsre::first(&timed_re(), "", &t) {
        let get = |i: usize| m.get(i).cloned().flatten().map(|(_, s)| s).unwrap_or_default();
        let (num, unit) = (get(1), get(2));
        if (num == "a" || num == "an") && !unit.starts_with('h') {
            return w(Kind::Pause);
        }
        let ms = duration_ms(&num, &unit);
        return if ms > 0 && ms <= MAX_DELAY_MS { Some(Word { kind: Kind::Delay, ms: Some(ms), bare: false }) } else { w(Kind::Pause) };
    }
    if jsre::test(&wrap_re(), "", &t) {
        return w(Kind::Wrap);
    }
    if jsre::test(&stop_re(), "", &t) {
        return w(Kind::Stop);
    }
    if jsre::test(&resume_re(), "", &t) {
        return w(Kind::Resume);
    }
    if jsre::test(&delay_re(), "", &t) {
        return w(Kind::Delay);
    }
    if jsre::test(&pause_re(), "", &t) {
        return w(Kind::Pause);
    }
    if jsre::test(&alarm_re(), "", &t) {
        return w(Kind::Alarm);
    }
    None
}

// ---- the lines (one short bubble each; Bob's own words, as Node says them) ----

pub const STOP: &str = "🛑 Stopped. Anything I already finished stays done.";
pub const STOP_WAITING: &str = "🛑 Cancelled. I won't pick it up again.";
pub const WRAP: &str = "⏸ Stopping after this step, as asked. Then I'll sum up what I have.";
pub const PAUSE: &str = "⏸ Paused. Say \"go on\" (or press Resume in Tasks) and I'll carry on from the last finished step.";
pub const RESUME: &str = "▶ Carrying on from where I stopped.";
pub const RESUMED_LATER: &str = "▶ Time's up, so I'm carrying on with it.";

/// stop-words.js span: a time in words.
fn span(ms: i64) -> String {
    let m = js::round(ms as f64 / 60000.0) as i64;
    if ms < 60000 {
        return format!("{} seconds", (js::round(ms as f64 / 1000.0) as i64).max(1));
    }
    if m < 60 {
        return if m == 1 { "a minute".into() } else { format!("{m} minutes") };
    }
    let h = js::round(m as f64 / 6.0) / 10.0;
    if h == 1.0 {
        "an hour".into()
    } else {
        format!("{} hours", js::num_text(h))
    }
}

pub fn delay_line(ms: Option<i64>) -> String {
    match ms {
        Some(ms) if ms > 0 => format!("⏰ Paused. I'll pick it back up in {}. \"Go on\" starts it sooner, \"stop\" ends it.", span(ms)),
        _ => "⏰ Paused for later. Say \"go on\" (or press Resume in Tasks) when you want it.".into(),
    }
}

/// stop-words.js clip.
fn clip(s: &str, n: usize) -> String {
    let t = js::trim(&jsre::replace(r"\s+", "g", s, " ")).to_string();
    if js::len16(&t) > n {
        format!("{}…", js::slice(&t, n - 1))
    } else {
        t
    }
}

pub fn alarm_line(on: &str) -> String {
    let was = if on.is_empty() { String::new() } else { format!("I was on: {}. ", clip(on, 80)) };
    format!("⏸ Paused, just in case. {was}Say \"stop\" to end it or \"go on\" to carry on.")
}

/// clip for the alarm line's fallback (the job's own words).
pub fn clip_text(s: &str, n: usize) -> String {
    clip(s, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(t: &str) -> Option<&'static str> {
        read(t, false).map(|w| w.kind.name())
    }

    /// Every message in tests/golden/stop-words.json (Node's own readStopWord, tests/prompts/gen-stop-words.mjs) reads
    /// the same here.
    #[test]
    fn words_match_nodes_list() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/stop-words.json");
        let text = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let list: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
        let mut bad = Vec::new();
        for c in &list {
            let want = &c["word"];
            let got = match read(c["text"].as_str().unwrap(), c["asking"] == true) {
                None => serde_json::Value::Null,
                Some(w) => {
                    let mut v = serde_json::json!({ "kind": w.kind.name() });
                    if let Some(ms) = w.ms {
                        v["ms"] = serde_json::json!(ms);
                    }
                    if w.bare {
                        v["bare"] = serde_json::json!(true);
                    }
                    v
                }
            };
            if &got != want {
                bad.push(format!("{:?} (asking {}): want {want}, got {got}", c["text"], c["asking"]));
            }
        }
        assert!(bad.is_empty(), "{} of {} differ:\n{}", bad.len(), list.len(), bad.join("\n"));
    }

    #[test]
    fn words_read_as_node_reads_them() {
        assert_eq!(kind("stop"), Some("stop"));
        assert_eq!(kind("No no!"), Some("stop"));
        assert_eq!(kind("no"), Some("stop"));
        assert_eq!(read("no", true), None);
        assert_eq!(kind("hold on"), Some("pause"));
        assert_eq!(kind("wait a minute"), Some("pause"));
        assert_eq!(kind("that'll do"), Some("wrap"));
        assert_eq!(kind("go on"), Some("resume"));
        assert_eq!(kind("park it"), Some("delay"));
        assert_eq!(kind("wtf"), Some("alarm"));
        assert_eq!(kind("don't stop the server"), None);
        assert_eq!(kind("how do I pause a video?"), None);
        assert_eq!(read("wait 10 minutes", false), Some(Word { kind: Kind::Delay, ms: Some(600_000), bare: false }));
        assert_eq!(read("give me a couple of minutes", false).and_then(|w| w.ms), Some(120_000));
        assert_eq!(read("wait 2 days", false).map(|w| w.kind), None);
        assert_eq!(read("pause for half an hour", false).and_then(|w| w.ms), Some(1_800_000));
    }

    #[test]
    fn lines() {
        assert_eq!(delay_line(Some(2000)), "⏰ Paused. I'll pick it back up in 2 seconds. \"Go on\" starts it sooner, \"stop\" ends it.");
        assert_eq!(delay_line(Some(600_000)), "⏰ Paused. I'll pick it back up in 10 minutes. \"Go on\" starts it sooner, \"stop\" ends it.");
        assert_eq!(delay_line(Some(5_400_000)), "⏰ Paused. I'll pick it back up in 1.5 hours. \"Go on\" starts it sooner, \"stop\" ends it.");
        assert_eq!(alarm_line(""), "⏸ Paused, just in case. Say \"stop\" to end it or \"go on\" to carry on.");
    }
}
