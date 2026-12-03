// Bob's instructions for the brain: the system prompt (persona.js systemPrompt and brain-prompting.js withLimits), the
// turn note that carries what changes every turn (brain-run-on.js turnNote, realState), and the hidden notes a turn
// adds before its first step (stale-asks.js, loop-help.js, job-steps.js, solo-effort.js).
//
// Prefix stability, as in Node: the system prompt says the time is "given in the note just before the latest message"
// and the time, the "Right now" line and the Effort line go in that note, so the start of the chat stays byte for byte
// the same from turn to turn and the engine keeps what it already read. The note is read once per turn (the clock is
// passed in as text), so the steps of one job send the same note too.

use super::tools::{self, Groups};
use super::{unsupported, who, words, Built, Effort, Env};
use serde_json::{json, Value};
use std::path::Path;

/// Which copy of Bob the prompt is for: the front desk (the chat itself) or a hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hat {
    Reviewer,
}

/// A file's text as util.js readText gives it (a byte-order mark dropped), or "" when it isn't there.
pub(crate) fn read_text(p: &Path) -> String {
    match std::fs::read_to_string(p) {
        Ok(t) => t.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(t),
        Err(_) => String::new(),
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
    js_head(&read_text(&env.home.data_dir.join("backstory.md")), 4000).to_string()
}

/// brain-prompting.js about(): the "aboutUser" setting and inn/bob/about-me.md, one per line.
pub fn about(env: &Env) -> String {
    let file = read_text(&env.home.data_dir.join("about-me.md"));
    let file = js_head(&file, 4000).trim().to_string();
    let set = env.cfg.get("aboutUser").and_then(Value::as_str).unwrap_or("").trim().to_string();
    [set, file].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}

/// brain-chats.js memory() with "Relevant memories only" and "Expiring memories" off: inn/bob-memory.md without its
/// [from: ...] tags (memory-more.js memoryForPrompt), the last 4000 characters.
pub fn memory(env: &Env) -> String {
    let file = env.cfg.get("memoryFile").and_then(Value::as_str).map(Into::into).unwrap_or_else(|| env.home.inn_dir.join("bob-memory.md"));
    let m = strip_from_tags(&read_text(&file));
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

/// persona.js systemPrompt, with no personality dials (check_settings refuses them).
pub fn system_prompt(env: &Env, hat: Option<Hat>, now: &str, copy: Option<&str>) -> String {
    let cfg = &env.cfg;
    let backstory = backstory(env);
    let about = about(env);
    let cat = cfg.get("catName").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(words::DEFAULT_CAT);
    let core = replace_first(words::CORE, "{{BACKSTORY}}", if backstory.trim().is_empty() { words::DEFAULT_BACKSTORY } else { backstory.trim() });
    let core = replace_first(&core, "{{ABOUT}}", &if about.is_empty() { String::new() } else { format!("{} ", about.trim()) });
    let core = replace_first(&core, "{{CAT}}", cat);
    let mut parts = vec![core];
    if hat.is_none() {
        parts.push(words::LOOK_DEFAULT.to_string());
    }
    parts.push(match hat {
        Some(Hat::Reviewer) => words::HAT_REVIEWER.replacen("{{COPY}}", &copy.map(|c| format!("you go by {c}")).unwrap_or_else(|| "a copy of Bob".into()), 1),
        None => words::FRONT_DESK.to_string(),
    });
    parts.push(format!("Current date and time for {{{{USER}}}}: {now}."));
    let text = parts.join("\n\n").replace("{{USER}}", &who(cfg));
    let memory = memory(env);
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
/// default path: Hands, plans, house style, cloud helpers and rented brains are refused by check_settings.
pub fn with_limits(env: &Env, prompt: String, desk: Option<&Groups>, hat: Option<Hat>) -> Built<String> {
    let cfg = &env.cfg;
    let who = who(cfg);
    let mut prompt = prompt;
    let fill = |s: &str| s.replace("{{WHO}}", &who).replace("{{PC}}", env.os.computer_word());
    // The Hands line only when a Hand group is added, or for hats.
    let hand_ids: Vec<String> = crate::hands::hands_here(os_key(env.os)).as_array().into_iter().flatten().filter_map(|h| h["id"].as_str().map(str::to_string)).collect();
    let hands_line = desk.is_none_or(|g| hand_ids.iter().any(|h| g.has(h)));
    if hands_line {
        prompt += &hands_prompt(env, desk.is_none());
    }
    if let Some(groups) = desk {
        prompt += &real_pc_prompt(env);
        prompt += &groups.toolbox_prompt();
    }
    let _ = fill;
    // web.js webPrompt (a line while Web search is off) and linkPrompt (a line while it is on).
    if super::run_tools::web_on(cfg) {
        prompt += &format!("\n\n{}", words::LINK_PROMPT);
    } else {
        prompt += &super::house::reword(&fill(if hat.is_some() { words::WEB_OFF_HAT } else { words::WEB_OFF_DESK }));
    }
    // A family's hidden tools are never named to it (tool-sets.js): every family this slice builds for hides
    // ask_specialist (Qwen), so its lines go; Qwen also hides pick_session, so no session line.
    if let Some(groups) = desk {
        if groups.hides("ask_specialist") {
            prompt = prompt.split('\n').filter(|l| !mentions_word(l, "use ask_specialist")).collect::<Vec<_>>().join("\n");
        }
        if !groups.hides("pick_session") {
            return unsupported("the session line (pick_session) for a brain family that doesn't hide it");
        }
    }
    let desk_on = hat.is_none();
    let can = env.can;
    if let Some(groups) = desk {
        if groups.has("pictures") && groups.usable("make_image") {
            prompt += &format!("\n\nWhen {who} asks to see, show, make, draw or paint a picture, call make_image yourself straight away, in the same reply, with a good prompt; for a short clip, make_video (slow, minutes). Then tell {who} the chat brain has to step out while the painter works. To change a picture (one attached, or one you made: reference \"last\"), call make_image with it as the reference and a short instruction saying only what to change, like \"Replace the hard hat with a silver tiara\", not a description of a whole new picture.");
        }
    }
    // The reference shelf (refs.js describe) is only read for picture work.
    if desk_on && shelf_has_pictures(env) {
        return unsupported("the reference picture shelf");
    }
    // Switches Bob may offer that are off (setup-offer.js switchesOff), less Web search, which has its own line.
    if desk_on && tools::offer_needed(env) {
        let off = tools::switches_off(env);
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
    if desk_on && can.pictures && !can.edits {
        prompt += "\n\nYour picture model can start from a reference picture but can't hold a character's exact look across new poses. If keeping a look matters, say a picture-edit model in Get models (left menu, Pictures & video) does that better.";
    }
    let missing: Vec<&str> = [(!can.pictures, "make pictures"), (!can.video, "make video clips"), (!can.music, "make music"), (!can.sfx, "make sound effects"), (!can.hearing, "hear voice input")].into_iter().filter(|(m, _)| *m).map(|(_, s)| s).collect();
    if desk_on && !missing.is_empty() {
        let hearing = if missing.contains(&"hear voice input") { " For hearing, call offer_setup with \"hearing\"." } else { "" };
        return Ok(format!("{prompt}\n\nNot set up on this replicant matrix yet: {}. When {who} asks for one of these, still call its tool (make_image, make_video, make_music, make_sound) with a good prompt: the app then shows a Set it up card with the size, and carries on with the job by itself once it's set up. Never call it an error and don't send them to menus.{hearing}", missing.join(", ")));
    }
    Ok(prompt)
}

fn os_key(os: super::Os) -> &'static str {
    match os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    }
}

/// brain-words.js realPcPrompt with the Apps Hand off (an Apps Hand that is on is refused by check_settings).
pub fn real_pc_prompt(env: &Env) -> String {
    let who = who(&env.cfg);
    let why = crate::hands::hand_off_why(&env.cfg, "apps", os_key(env.os));
    format!("\n\nYou live on {who}'s real {}; the apps, windows and files are real, not a simulation (only your Idle Process workspace is make-believe). Never call the PC simulated or virtual. Driving apps (open, click, type in them) needs the Apps hand, which is off: {why} If asked to drive, say that and offer to start as soon as it's on.", env.os.computer_word())
}

/// hands.js handsPrompt: which Hands Bob has right now, the rules they follow, and why the others are off. `hat`: a
/// copy of Bob, told only what it can act on. Only the Files Hand's own line is ported (check_settings refuses the
/// others and "Work without asking").
pub fn hands_prompt(env: &Env, hat: bool) -> String {
    let cfg = &env.cfg;
    let os = os_key(env.os);
    let who = who(cfg);
    let big = match cfg.get("userName").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "The user".to_string(),
    };
    let hs = crate::hands::settings(cfg);
    let all: Vec<(String, String)> = crate::hands::hands_here(os).as_array().into_iter().flatten().map(|h| (h["id"].as_str().unwrap_or("").to_string(), h["label"].as_str().unwrap_or("").to_string())).collect();
    let on: Vec<&(String, String)> = all.iter().filter(|(id, _)| crate::hands::hand_on(cfg, id, os)).collect();
    let off: Vec<&(String, String)> = all.iter().filter(|(id, _)| !crate::hands::hand_on(cfg, id, os)).collect();
    let plain = |id: &str| hs["held"] != true && hs[id]["on"] != true;
    let plain_ids: Vec<&str> = off.iter().map(|(id, _)| id.as_str()).filter(|id| plain(id)).collect();
    let mut why: Vec<String> = Vec::new();
    for (id, _) in off.iter().filter(|(id, _)| !plain(id)) {
        let w = crate::hands::hand_off_why(cfg, id, os);
        if !why.contains(&w) {
            why.push(w);
        }
    }
    if plain_ids.len() == 1 {
        why.push(crate::hands::hand_off_why(cfg, plain_ids[0], os));
    } else if !plain_ids.is_empty() {
        why.push(if hs["enabled"] == true { format!("{big} can turn them on in Settings, Hands.") } else { format!("Hands are off in Settings. {big} can turn on \"Let Bob use Hands\" and the Hand they want in Settings, Hands.") });
    }
    let off_line = if !off.is_empty() && !hat {
        format!("\n\nHands that are off right now (you have no tool for them): {}. {} If asked for one of these, call offer_setup with hand:<its id> ({}): the app shows a card that switches it on with one press, and the job carries on after. Say in one line that it's off; don't refuse without a reason or make one up.", off.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("; "), why.join(" "), off.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", "))
    } else {
        String::new()
    };
    let real_line = format!("\n\nNever say you did something on {who}'s {} (opened, typed, clicked, moved, ran) unless a tool result in this turn says it was done. Hands act on it for real. When a Hand tool fails, tell {who} the error it gave you, in plain words, and never blame a simulation or a virtual OS. If an earlier try in this chat failed, call the tool again instead of repeating that result: you may have been updated since.", env.os.computer_word());
    if on.is_empty() {
        return format!("{real_line}{off_line}");
    }
    let labels = on.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("; ");
    let ask_line = format!(" Every action shows a card and waits for a click, so describe the plan briefly and call the tool; don't ask in words first.{} If {who} says no, don't try another way round.", if hat { "" } else { " When a job needs two or more OKs, call ask_together first." });
    if hat {
        return format!("\n\nHands {who} switched on: {labels}.{ask_line}{real_line}");
    }
    let files = if crate::hands::hand_on(cfg, "files", os) {
        let m = env.machine.clone().unwrap_or_else(crate::Machine::test);
        let roots = crate::hands::hands_roots(&crate::hands::Cx { cfg, m: &m, config_file: env.home.config_file.clone() });
        format!(" Files: only in {}. To undo a file job, call undo_files; it keeps the record, so don't answer from memory.", if roots.is_empty() { "(no folders ticked yet)".to_string() } else { roots.join("; ") })
    } else {
        String::new()
    };
    let sort = if crate::hands::hand_on(cfg, "sort", os) {
        let m = env.machine.clone().unwrap_or_else(crate::Machine::test);
        let roots = crate::hands::hands_roots(&crate::hands::Cx { cfg, m: &m, config_file: env.home.config_file.clone() });
        let rules: Vec<String> = crate::hands::settings(cfg)["sortRules"].as_array().into_iter().flatten().filter(|r| crate::js::truthy(r.get("on")) && crate::js::truthy(r.get("pattern"))).map(|r| crate::js::string(r.get("label"))).collect();
        format!(" Sort and rename: sort_files works in {} with {who}'s rules from Settings ({}); only they change them.", if roots.is_empty() { "(no folders ticked yet)".to_string() } else { roots.join("; ") }, if rules.is_empty() { "none on".to_string() } else { rules.join(", ") })
    } else {
        String::new()
    };
    format!("\n\nHands {who} switched on: {labels}.{files}{sort}{ask_line}{real_line}{off_line}")
}

/// /\b<phrase>\b/ on one line (ASCII word edges, as JS).
fn mentions_word(line: &str, phrase: &str) -> bool {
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
fn shelf_has_pictures(env: &Env) -> bool {
    let index = env.home.inn_dir.join("references").join("refs.json");
    crate::home::read_json(&index).and_then(|v| v.as_array().cloned()).is_some_and(|list| list.iter().any(|r| r.get("kind").and_then(Value::as_str) != Some("chat")))
}

/// brain-words.js realState: the "Right now" line. `turn` is the chat's user message count (the cat shows up on
/// turns 7, 27, 47 ..., with a moment picked by the real clock; flow.rs refuses those turns).
pub fn real_state(env: &Env, model: &str, session: &str, waiting: usize) -> String {
    let gb = |b: f64| format!("{:.1}", b / 1e9);
    let used = env.ram_total.saturating_sub(env.ram_free) as f64;
    let wait = if waiting > 0 { format!("{waiting} more message{} waiting", if waiting == 1 { "" } else { "s" }) } else { "nothing else waiting".into() };
    let model = if model.is_empty() { "no brain" } else { model };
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
/// blank line. No meanwhile line, preset, guest note, job helpers or cat: check_settings and flow.rs refuse the
/// settings and turns that bring them. The waiting-offer line and recalled bits are added by flow.rs at each step.
pub fn turn_note(env: &Env, now: &str, state: &str, effort: Effort, solo: bool) -> String {
    let who = who(&env.cfg);
    let effort_line = if solo { solo_prompt(effort, "{{USER}}") } else { effort_prompt(effort).to_string() };
    let extras: String = [state.to_string(), effort_line].into_iter().filter(|x| !x.is_empty()).map(|x| format!("\n\n{}", x.replace("{{USER}}", &who))).collect();
    format!("Current date and time for {who}: {now}.{extras}")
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
