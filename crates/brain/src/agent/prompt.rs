// Bob's instructions for the brain: the system prompt (persona.js systemPrompt and brain-prompting.js withLimits), the
// turn note that carries what changes every turn (brain-run-on.js turnNote, realState), and the hidden notes a turn
// adds before its first step (stale-asks.js, loop-help.js, job-steps.js, solo-effort.js).
//
// Prefix stability, as in Node: the system prompt says the time is "given in the note just before the latest message"
// and the time, the "Right now" line and the Effort line go in that note, so the start of the chat stays byte for byte
// the same from turn to turn and the engine keeps what it already read. The note is read once per turn (the clock is
// passed in as text), so the steps of one job send the same note too.

use super::tools::{self, Groups};
use super::{who, words, Built, Effort, Env};
use crate::js;
use serde_json::{json, Value};
use std::path::Path;

/// Which copy of Bob the prompt is for: the front desk (the chat itself) or a hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hat {
    Reviewer,
    /// The coding helper (Bob's workbench copy).
    Tinker,
    /// The spreadsheets helper (Bob's ledger copy).
    Ledger,
    /// The research helper (Bob's scouting copy).
    Scout,
    /// The images and video helper (Bob's painter copy).
    Painter,
}

impl Hat {
    /// persona.js HATS by id (ask_specialist's hat).
    pub fn from_id(id: &str) -> Option<Hat> {
        Some(match id {
            "reviewer" => Hat::Reviewer,
            "tinker" => Hat::Tinker,
            "ledger" => Hat::Ledger,
            "scout" => Hat::Scout,
            "painter" => Hat::Painter,
            _ => return None,
        })
    }
    pub fn id(self) -> &'static str {
        match self {
            Hat::Reviewer => "reviewer",
            Hat::Tinker => "tinker",
            Hat::Ledger => "ledger",
            Hat::Scout => "scout",
            Hat::Painter => "painter",
        }
    }
    /// brain-words.js PLAIN_HATS: the hat's plain name, which Lightsmith also uses as the copy's name (no pun names).
    pub fn label(self) -> &'static str {
        match self {
            Hat::Reviewer => "Review",
            Hat::Tinker => "Coding",
            Hat::Ledger => "Spreadsheets",
            Hat::Scout => "Research",
            Hat::Painter => "Images & video",
        }
    }
    fn words(self) -> &'static str {
        match self {
            Hat::Reviewer => words::HAT_REVIEWER,
            Hat::Tinker => words::HAT_TINKER,
            Hat::Ledger => words::HAT_LEDGER,
            Hat::Scout => words::HAT_SCOUT,
            Hat::Painter => words::HAT_PAINTER,
        }
    }
}

/// A file's text as util.js readText gives it (a byte-order mark dropped), or "" when it isn't there. A locked file
/// (Lock my chats and memory) opens with the key held, and is "" with none.
pub(crate) fn read_text(p: &Path) -> String {
    // A file kept scrambled (Lock my chats and memory, or a person's own passcode) opens with the key held for it.
    match crate::chats::read_vault_text(p) {
        Ok(Some(t)) => t.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(t),
        _ => String::new(),
    }
}

/// JS s.slice(0, n): the first n UTF-16 units (cut at a whole character).
pub(crate) fn js_head(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// JS s.slice(-n): the last n UTF-16 units (cut at a whole character).
pub(crate) fn js_tail(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > n {
            return &s[i + c.len_utf8()..];
        }
    }
    s
}

/// JS string length in UTF-16 units.
pub(crate) fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JS String.prototype.replace with a string: the first match only.
fn replace_first(s: &str, from: &str, to: &str) -> String {
    s.replacen(from, to, 1)
}

/// brain-prompting.js backstory(): inn/bob/backstory.md, first 4000 characters.
pub fn backstory(env: &Env) -> String {
    if crate::mesh_jobs::guest_of(&env.cfg).is_some_and(|g| g["public"] == true) {
        return String::new();
    }
    js_head(&read_text(&env.home.data_dir.join("backstory.md")), 4000).to_string()
}

/// brain-prompting.js about(): the "aboutUser" setting and inn/bob/about-me.md, one per line.
pub fn about(env: &Env) -> String {
    if crate::mesh_jobs::hushed(&env.cfg) {
        return String::new();
    }
    let file = read_text(&env.home.data_dir.join("about-me.md"));
    let file = js_head(&file, 4000).trim().to_string();
    let set = env.cfg.get("aboutUser").and_then(Value::as_str).unwrap_or("").trim().to_string();
    [set, file].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}

/// brain-chats.js memory(): inn/bob-memory.md without its [from: ...] tags (memory-more.js memoryForPrompt), the last
/// 4000 characters. With Expiring memories on, lines whose day has passed (`today`, YYYY-MM-DD) are left out.
pub fn memory(env: &Env, today: &str) -> String {
    if crate::mesh_jobs::hushed(&env.cfg) {
        return String::new();
    }
    let file = env.cfg.get("memoryFile").and_then(Value::as_str).map(Into::into).unwrap_or_else(|| env.home.inn_dir.join("bob-memory.md"));
    let day = if super::recall::expiry_on(&env.cfg) { today } else { "" };
    let mut m = read_text(&file);
    if !day.is_empty() {
        m = super::recall::drop_expired(&m, day).0;
    }
    let m = strip_from_tags(&m);
    // 1.5.79: with Relevant memories only on, the instructions keep only the [always] lines; the rest come per message.
    if super::recall::recall_on(&env.cfg) {
        return super::recall::always_text(&m, day);
    }
    if js_len(&m) > 4000 {
        js_tail(&m, 4000).to_string()
    } else {
        m
    }
}

/// text.replace(/\s*\[from:\s*[^\]]*\]/gi, '').
fn strip_from_tags(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(at) = lower.find("[from:") else {
            out.push_str(rest);
            return out;
        };
        let Some(close) = rest[at..].find(']') else {
            out.push_str(rest);
            return out;
        };
        // the whitespace before the tag goes too
        let keep = rest[..at].trim_end_matches(|c: char| c.is_whitespace());
        out.push_str(keep);
        rest = &rest[at + close + 1..];
    }
}

/// persona.js systemPrompt without Bob's flavour (house.rs persona edits: no backstory jokes, pun names, workspace, cat,
/// look or pet words). Personality dials and the cat's name are never read: Lightsmith has neither.
pub fn system_prompt(env: &Env, hat: Option<Hat>, now: &str, copy: Option<&str>, today: &str) -> String {
    let cfg = &env.cfg;
    let backstory = backstory(env);
    let about = about(env);
    let core = replace_first(words::CORE, "{{BACKSTORY}}", if backstory.trim().is_empty() { words::DEFAULT_BACKSTORY } else { backstory.trim() });
    let core = replace_first(&core, "{{ABOUT}}", &if about.is_empty() { String::new() } else { format!("{} ", about.trim()) });
    let mut parts = vec![core];
    if hat.is_none() {
        parts.push(words::LOOK_DEFAULT.to_string());
    }
    parts.push(match hat {
        Some(h) => h.words().to_string(),
        None => words::FRONT_DESK.to_string(),
    });
    parts.push(format!("Current date and time for {{{{USER}}}}: {now}."));
    // The edits go on before the markers are filled, so a user's name never stops them matching.
    let text = super::house::persona(&parts.join("\n\n"));
    let text = replace_first(&text, "{{CAT}}", words::DEFAULT_CAT);
    let text = replace_first(&text, "{{COPY}}", &copy.map(|c| format!("you go by {c}")).unwrap_or_else(|| "a copy of Bob".into()));
    let text = text.replace("{{USER}}", &who(cfg));
    let memory = memory(env, today);
    // Node names the user here as the setting holds it (`user` with a default of "the user" only when it is unset).
    let user = match cfg.get("userName").and_then(Value::as_str) {
        Some(s) => s.to_string(),
        None => "the user".into(),
    };
    if memory.trim().is_empty() {
        text
    } else {
        format!("{text}\n\nThings you remember about {user} (from your memory file):\n{}", memory.trim())
    }
}

/// brain-prompting.js withLimits for the front desk (`loaded` = the tool groups this step has) or a hat. Only the
/// default path: Hands and a rented brain in its slot are refused by check_settings.
pub fn with_limits(env: &Env, prompt: String, desk: Option<&Groups>, hat: Option<Hat>) -> Built<String> {
    let cfg = &env.cfg;
    let who = who(cfg);
    let mut prompt = prompt;
    let fill = |s: &str| s.replace("{{WHO}}", &who).replace("{{PC}}", env.os.computer_word());
    // hands.js handsPrompt: the Hands line only when a Hand group is added, or for hats and the start of a chat.
    let hands_line = desk.is_none_or(|g| super::tools::data()["hands"].as_object().is_some_and(|h| h.keys().any(|id| g.has(id))));
    if hands_line {
        prompt += &super::hands_run::hands_prompt(env, hat.is_some())?;
    }
    if let Some(groups) = desk {
        // brain-words.js realPcPrompt: the Apps hand's words to drive while it is on, else its own reason it is off.
        let pc = if cfg.get("userName").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) { words::REAL_PC_HANDS_OFF } else { words::REAL_PC_HANDS_OFF_NO_NAME };
        let os = match env.os {
            super::Os::Win => "win",
            super::Os::Mac => "mac",
            super::Os::Linux => "linux",
        };
        let off_text = if pc == words::REAL_PC_HANDS_OFF { "Hands are off in Settings. {{WHO}} can turn on \"Let Bob use Hands\" and \"Open and use apps\" in Settings, Hands." } else { "Hands are off in Settings. The user can turn on \"Let Bob use Hands\" and \"Open and use apps\" in Settings, Hands." };
        if crate::hands::hand_on(cfg, "apps", os) {
            // The Apps Hand on: the same first part, then the words to drive (apps_hand.rs real_pc_on).
            let base = pc.split(" Driving apps").next().unwrap_or(pc);
            prompt += &fill(&super::apps_hand::real_pc_on(base, &super::who(cfg), super::tools::free_on(cfg)));
        } else {
            prompt += &fill(&pc.replace(off_text, &crate::hands::hand_off_why(cfg, "apps", os)));
        }
        prompt += &groups.toolbox_prompt();
    }
    // web.js webPrompt (a line while Web search is off) and linkPrompt (a line while it is on).
    if super::run_tools::web_on(cfg) {
        prompt += &format!("\n\n{}", words::LINK_PROMPT);
    } else {
        prompt += &fill(if hat.is_some() { words::WEB_OFF_HAT } else { words::WEB_OFF_DESK });
    }
    // A family's hidden tools are never named to it (tool-sets.js): Qwen and GPT-OSS hide ask_specialist, so its lines
    // go; Qwen hides pick_session, so it gets no session line (auto-session.js autoSessionPrompt, front desk only).
    if let Some(groups) = desk {
        if groups.hides("ask_specialist") || crate::chat_heads::of_turn(cfg).is_some() {
            prompt = prompt.split('\n').filter(|l| !mentions_word(l, "use ask_specialist")).collect::<Vec<_>>().join("\n");
        }
        if !groups.hides("pick_session") && crate::chat_heads::of_turn(cfg).is_none() {
            prompt += &super::auto_session::prompt_line(cfg);
        }
    }
    // plan.js planPrompt: front desk only, and nothing while Plan before big jobs is off.
    if desk.is_some() && super::is_true(cfg, "/planFirst") {
        prompt += "\n\n\"Plan before big jobs\" is on. Before a big job, call show_plan first, before any other tool. Big means: three or more steps, anything that changes files, runs commands or uses apps more than once, or anything that takes more than a few minutes (a video clip, a song, a cloud helper, a long coding job). List every step in plain words, in order. For a step that needs an OK, add the exact tool and args you will use, so its OK goes on the same card. Then wait for the answer and do what it says. Don't use it for questions, chat or one quick thing.";
    }
    prompt += &house_style_prompt(cfg.get("houseStyle"), &who);
    // brain-prompting.js: the main project (Settings, Projects) is the one "my project" means.
    if let Some(main) = cfg.get("defaultProject").and_then(Value::as_str).filter(|d| !d.is_empty() && cfg.pointer("/projects").and_then(Value::as_object).is_some_and(|p| p.get(*d).is_some_and(|v| js::truthy(Some(v))))) {
        let name = cfg.get("userName").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "The user".into());
        prompt += &format!("\n\n{name}'s main project is {main}. When they say \"my project\" without a name, it's that one.");
    }
    let desk_on = hat.is_none();
    // Picture work (brain-prompting.js pictureWork): the front desk, or the images and video helper.
    let picture_work = desk_on || hat == Some(Hat::Painter);
    let can = env.can;
    if let Some(groups) = desk {
        if groups.has("pictures") && groups.usable("make_image") {
            prompt += &format!("\n\nWhen {who} asks to see, show, make, draw or paint a picture, call make_image yourself straight away, in the same reply, with a good prompt; for a short clip, make_video (slow, minutes). Then tell {who} the chat brain has to step out while the painter works. To change a picture (one attached, or one you made: reference \"last\"), call make_image with it as the reference and a short instruction saying only what to change, like \"Replace the hard hat with a silver tiara\", not a description of a whole new picture.");
        }
    }
    // cloud.js: the helpers switched on, front desk only (a hat has none of the tools).
    if desk_on {
        prompt += &super::cloud_helpers::prompt_line(&who, &super::cloud_helpers::helpers(env));
        prompt += &crate::rental_run::prompt_line(&who, cfg);
        prompt += &crate::chat_heads::prompt_line(cfg);
    }
    // The reference shelf (refs.js describe) is only read for picture work.
    if picture_work {
        let shelf = crate::refs::describe(&env.home.inn_dir);
        if !shelf.is_empty() {
            prompt += &format!("\n\n{shelf}");
        }
    }
    // Switches Bob may offer that are off (setup-offer.js switchesOff), less Web search, which has its own line.
    if desk_on && tools::offer_needed(env) {
        let off = tools::switches_off(env);
        // Hands, when the Hands line is in, already have their own line saying so.
        let names: Vec<String> = off.iter().filter(|k| k.key != "web" && !(hands_line && k.key.starts_with("hand:"))).map(|k| k.name.clone()).collect();
        let hand_names: Vec<&str> = names.iter().filter_map(|n| n.strip_prefix("Let Bob use Hands, ")).collect();
        let mut off_names: Vec<String> = names.iter().filter(|n| !n.starts_with("Let Bob use Hands, ")).cloned().collect();
        if !hand_names.is_empty() {
            off_names.push(format!("Let Bob use Hands ({})", hand_names.join(", ")));
        }
        if !names.is_empty() {
            prompt += &format!("\n\nWhen a job needs something else that is switched off ({}), call offer_setup with that setting: the app shows a card to switch it on, and the job carries on after the click. Say in one line what it does; never just refuse.", off_names.join("; "));
        }
    }
    if picture_work && can.pictures && !can.edits {
        prompt += "\n\nYour picture model can start from a reference picture but can't hold a character's exact look across new poses. If keeping a look matters, say a picture-edit model in Get models (left menu, Pictures & video) does that better.";
    }
    let missing: Vec<&str> = [(!can.pictures, "make pictures"), (!can.video, "make video clips"), (!can.music, "make music"), (!can.sfx, "make sound effects"), (!can.hearing, "hear voice input")].into_iter().filter(|(m, _)| *m).map(|(_, s)| s).collect();
    if picture_work && !missing.is_empty() {
        let hearing = if desk_on && missing.contains(&"hear voice input") { " For hearing, call offer_setup with \"hearing\"." } else { "" };
        return Ok(super::house::reword(&format!("{prompt}\n\nNot set up on this replicant matrix yet: {}. When {who} asks for one of these, still call its tool (make_image, make_video, make_music, make_sound) with a good prompt: the app then shows a Set it up card with the size, and carries on with the job by itself once it's set up. Never call it an error and don't send them to menus.{hearing}", missing.join(", "))));
    }
    Ok(super::house::reword(&prompt))
}

/// house-style.js houseStylePrompt: the defaults to use when a request doesn't say, or "" when nothing is set. The
/// tool defaults (applyHouseStyle) wait for the picture, clip, music and sound tools.
pub fn house_style_prompt(hs: Option<&Value>, user: &str) -> String {
    let c = crate::config::clean_house_style(hs);
    let describe = |o: &serde_json::Map<String, Value>| -> String {
        o.iter()
            .map(|(k, v)| match (k.as_str(), v) {
                ("seconds", v) => format!("{} seconds", crate::js::string(Some(v))),
                ("vocals", Value::String(x)) if x == "lyrics" => "with lyrics".into(),
                ("morning" | "afternoon" | "evening" | "night", Value::String(x)) => format!("{k} = {x}"),
                (_, Value::String(x)) => x.clone(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let parts: Vec<String> = [("music", "music"), ("pictures", "pictures"), ("video", "clips"), ("sfx", "sound effects"), ("times", "times of day")]
        .into_iter()
        .filter_map(|(g, name)| c.get(g).and_then(Value::as_object).map(|o| format!("{name}: {}", describe(o))))
        .collect();
    if parts.is_empty() {
        return String::new();
    }
    format!("\n\n{user}'s house style, for when a request doesn't say (use it instead of asking, and say which defaults you used): {}. Anything {user} says in the request wins.", parts.join("; "))
}

/// /\b<phrase>\b/ on one line (ASCII word edges, as JS).
pub(crate) fn mentions_word(line: &str, phrase: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let mut from = 0;
    while let Some(i) = line[from..].find(phrase) {
        let at = from + i;
        let before = line[..at].chars().next_back();
        let after = line[at + phrase.len()..].chars().next();
        if !word(before) && !word(after) {
            return true;
        }
        from = at + 1;
    }
    false
}

/// refs.js describe() has something to say: a saved reference picture that isn't only from a chat.
/// brain-words.js realState: the "Right now" line. `turn` is the chat's user message count (the cat shows up on
/// turns 7, 27, 47 ..., with a moment picked by the real clock; flow.rs refuses those turns).
pub fn real_state(env: &Env, model: &str, session: &str, waiting: usize) -> String {
    let gb = |b: f64| format!("{:.1}", b / 1e9);
    let used = env.ram_total.saturating_sub(env.ram_free) as f64;
    let wait = if waiting > 0 { format!("{waiting} more message{} waiting", if waiting == 1 { "" } else { "s" }) } else { "nothing else waiting".into() };
    let head = crate::chat_heads::of_model(model).map(|h| h.model(&env.cfg));
    let model = head.as_deref().unwrap_or(if model.is_empty() { "no brain" } else { model });
    format!("Right now (real, from the app): you're thinking on {model} in the {session} session; {wait}; the PC's RAM is {} of {} GB in use.", gb(used), gb(env.ram_total as f64))
}

/// moot.js effortPrompt (Effort on one brain off).
pub fn effort_prompt(e: Effort) -> &'static str {
    match e {
        Effort::Low => "",
        Effort::Medium => "Effort is Medium: {{USER}} wants a thought-through answer. Plan briefly, check facts with your tools when it matters, and answer completely.",
        Effort::High => "Effort is High: {{USER}} wants the best answer, not the fastest. Plan first, check facts with your tools, and answer completely. Re-read your answer for mistakes and clarity before handing it over. Your reviewer copy checks the result, so never claim something was tested or checked unless a tool result shows it.",
        Effort::Extreme => "Effort is Extreme: {{USER}} wants the best answer, not the fastest. Plan first, check facts with your tools, and answer completely. Re-read your answer for mistakes and clarity before handing it over. Your reviewer copy checks the result (and, for code, the research and the plan first), so never claim something was tested or checked unless a tool result shows it.",
    }
}

/// solo-effort.js soloPrompt (Effort on one brain on).
pub fn solo_prompt(e: Effort, user: &str) -> String {
    match e {
        Effort::Low => String::new(),
        Effort::Medium => format!("Effort is Medium: {user} wants a thought-through answer. Plan first, then do the steps."),
        _ => format!("Effort is {}: {user} wants the best answer, not the fastest. You will review your own work before {user} sees it, so never claim something was tested or checked unless a tool result shows it.", if e == Effort::High { "High" } else { "Max" }),
    }
}

/// The turn note (brain-run-on.js turnNote): the time read at the start of the turn, then the extras, each after a
/// blank line, the Jobs helpers' lines last. No meanwhile line or preset: check_settings refuses
/// the settings that bring them. Bob's cat moments are left out. The waiting-offer line and recalled bits are added by flow.rs at each step.
pub fn turn_note(env: &Env, now: &str, state: &str, effort: Effort, solo: bool) -> String {
    let who = who(&env.cfg);
    // A chat head has no reviewer copy: it is asked once, and its own thinking carries the effort.
    let effort = if crate::chat_heads::of_turn(&env.cfg).is_some() && effort.careful() { Effort::Medium } else { effort };
    let effort_line = if solo { solo_prompt(effort, "{{USER}}") } else { effort_prompt(effort).to_string() };
    // A job from another Mesh device: who sent it, and what it may use (share-jobs.js guestNote).
    let guest = crate::mesh_jobs::guest_of(&env.cfg).and_then(|g| g["note"].as_str()).unwrap_or("").to_string();
    let extras: String = [state.to_string(), guest, effort_line, super::job_helps::prompt(&env.cfg)].into_iter().filter(|x| !x.is_empty()).map(|x| format!("\n\n{}", x.replace("{{USER}}", &who))).collect();
    format!("{}{who}: {now}.{extras}", super::request::TURN_NOTE_START)
}

/// stale-asks.js settleOld: before a new message goes in, an old carry-on note goes, and an ask that never got an
/// answer is marked. Changes msgs in place; returns how many changes.
pub fn settle_old(msgs: &mut Vec<Value>) -> usize {
    const STOPPED_NOTE: &str = "[Bob note, not from the user: the ask above was stopped before it got an answer. Don't do it now unless they ask for it again; answer their newest message.]";
    let carry_on = |m: &Value| {
        let t = m.get("content").and_then(Value::as_str).unwrap_or("").trim();
        let end = "Do what they asked.]";
        t.starts_with("[Bob note, not from the user:") && t.ends_with(end) && {
            let before = t[..t.len() - end.len()].chars().next_back();
            !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        }
    };
    let mut n = 0;
    let mut i = msgs.len();
    while i > 0 {
        i -= 1;
        let m = &msgs[i];
        if m.get("role") == Some(&json!("system")) && super::truthy(m.get("hidden")) && carry_on(m) {
            msgs.remove(i);
            n += 1;
        }
    }
    let answered = |m: &Value| m.get("role") == Some(&json!("assistant")) && (m.get("content").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) || m.get("tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
    let mut i = 0;
    while i < msgs.len() {
        if msgs[i].get("role") != Some(&json!("user")) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut got = false;
        while j < msgs.len() && msgs[j].get("role") != Some(&json!("user")) {
            if answered(&msgs[j]) {
                got = true;
            }
            j += 1;
        }
        if !got && !msgs[i + 1..j].iter().any(|x| x.get("role") == Some(&json!("system")) && x.get("content") == Some(&json!(STOPPED_NOTE))) {
            msgs.insert(i + 1, json!({ "role": "system", "content": STOPPED_NOTE, "hidden": true }));
            n += 1;
        }
        i += 1;
    }
    n
}

/// loop-help.js onTrackNote: on a long job (two or more rounds of tool calls this turn), a short "where we are" note
/// goes last. `turn` is the turn's messages; `max` the step cap, when the run has one (a part of a Max job).
pub fn on_track_note(ask: &str, turn: &[Value], step: usize, max: Option<usize>, who: &str) -> String {
    let rounds = turn.iter().filter(|m| m["role"] == "assistant" && m.get("tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty())).count();
    if rounds < 2 {
        return String::new();
    }
    let tools: Vec<&Value> = turn.iter().filter(|m| m["role"] == "tool").collect();
    let done: Vec<String> = tools[tools.len().saturating_sub(6)..]
        .iter()
        .map(|m| {
            let t = squash(m.get("content").and_then(Value::as_str).unwrap_or(""));
            let low = t.to_ascii_lowercase();
            let bad = ["error:", "(not run", "(not done", "(not read"].iter().any(|p| low.starts_with(p));
            let name = m.get("tool_name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("tool");
            format!("{name} {}: {}{}", if bad { "failed" } else { "ok" }, js_head(&t, 70), if js_len(&t) > 70 { "…" } else { "" })
        })
        .collect();
    let of = max.map(|m| format!(" of {m}")).unwrap_or_default();
    let mut lines = vec![format!("Where we are (written by the app, step {}{of}). {who} asked: \"{}\"", step + 1, js_head(&squash(ask), 240))];
    if !done.is_empty() {
        lines.push(format!("Done so far: {}", done.join(" / ")));
    }
    let left = max.map(|m| m.saturating_sub(step));
    lines.push(match left {
        Some(l) if l <= 2 => format!("Only {l} step{} left: answer now with what you have, unless one more call is really needed.", if l == 1 { "" } else { "s" }),
        _ => "Keep going on what is still missing, or answer if you have it all.".into(),
    });
    lines.join("\n")
}

/// .replace(/\s+/g, ' ').trim()
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
