//! What you say, turned into a command. Speech comes back from the transcriber as ordinary text ("Set speed to one
//! hundred fifty.", "mining mode", "Limiter quarter"), so this matches words, not exact sentences: punctuation goes,
//! numbers said as words become digits, and a phrase is found anywhere in what you said.
//!
//! Game actions are only ever from the list below. The game also offers destructive actions (self-destruct, eject);
//! those are never sent.
use super::macros::{Job, Macro};
use super::target::Kind;

/// One thing to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A game action by its name, and what to say once it is sent.
    Action(&'static str, &'static str),
    /// A job for the hands (keypresses), and what to say when it starts, if anything.
    Hands(Job, Option<String>),
    /// What a mining scan's RS number means ("rs 6340"), worked out in mining.rs.
    Rs(u32),
}

/// The game actions we send, with the phrases that ask for them (first match wins, so longer phrases go first) and
/// the reply. Action names are the game's own, as listed by the sc-telemetry project from a PTU 5.0 build.
pub const ACTIONS: &[(&[&str], &str, &str)] = &[
    (&["navigation mode", "nav mode"], "v_master_mode_set_nav", "Navigation mode"),
    (&["scm mode", "s c m mode", "combat mode"], "v_master_mode_set_scm", "SCM mode"),
    (&["mining mode", "mining"], "v_set_mining_mode", "Mining mode"),
    (&["salvage mode", "salvage"], "v_set_salvage_mode", "Salvage mode"),
    (&["scanning mode", "scan mode", "scanning"], "v_set_scan_mode", "Scanning mode"),
    (&["engage quantum", "quantum jump", "quantum travel", "jump now"], "v_toggle_qdrive_engagement", "Engaging quantum"),
    (&["quantum mode", "quantum drive"], "v_set_quantum_mode", "Quantum mode"),
    (&["gear up", "retract gear", "retract landing gear", "landing gear up"], "v_retract_landing_system", "Gear up"),
    (&["gear down", "deploy gear", "deploy landing gear", "landing gear down"], "v_deploy_landing_system", "Gear down"),
    (&["lights on"], "v_lights_on", "Lights on"),
    (&["lights off"], "v_lights_off", "Lights off"),
    (&["flight ready", "power up the ship", "start up"], "v_flightready", "Flight ready"),
    (&["power on"], "v_power_set_on", "Power on"),
    (&["power off", "power down"], "v_power_set_off", "Power off"),
];

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
    "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

/// Lowercase words with digits for numbers: "Set speed to One Hundred Fifty." -> "set speed to 150".
/// "one fifty" (said as a speed) reads as 150, and "1,250" as 1250.
pub fn normalize(text: &str) -> String {
    let cleaned: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '%' { c } else if c == ',' || c == '\'' { '\0' } else { ' ' }).filter(|c| *c != '\0').collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if let Some((n, used)) = number_at(&words[i..]) {
            out.push(n.to_string());
            i += used;
        } else {
            out.push(words[i].replace('%', " percent").trim().to_string());
            i += 1;
        }
    }
    out.join(" ")
}

fn small(w: &str) -> Option<u64> {
    ONES.iter().position(|o| *o == w).map(|n| n as u64).or_else(|| TENS.iter().position(|t| !t.is_empty() && *t == w).map(|n| n as u64 * 10))
}

/// A number said in words (or digits) at the start of `w`, and how many words it took.
fn number_at(w: &[&str]) -> Option<(u64, usize)> {
    if let Ok(n) = w[0].parse::<u64>() {
        return Some((n, 1));
    }
    let (mut total, mut current, mut used) = (0u64, 0u64, 0usize);
    let mut last_small: Option<u64> = None;
    while used < w.len() {
        let word = w[used];
        if word == "and" && used > 0 && used + 1 < w.len() && small(w[used + 1]).is_some() {
            used += 1;
            continue;
        }
        if let Some(n) = small(word) {
            match last_small {
                // "fifty five": tens then ones.
                Some(prev) if prev >= 20 && prev % 10 == 0 && n < 10 => current += n,
                // "one fifty": hundreds said short, as pilots do.
                Some(prev) if prev < 10 && n >= 10 && current == prev => current = prev * 100 + n,
                Some(_) => break,
                None => current += n,
            }
            last_small = Some(n);
        } else if word == "hundred" && used > 0 {
            current = current.max(1) * 100;
            last_small = None;
        } else if word == "thousand" && used > 0 {
            total += current.max(1) * 1000;
            current = 0;
            last_small = None;
        } else {
            break;
        }
        used += 1;
    }
    (used > 0).then_some((total + current, used))
}

fn has(text: &str, phrase: &str) -> bool {
    let t = format!(" {text} ");
    t.contains(&format!(" {phrase} "))
}

/// Which plugin is listening. TACCO hears ship commands; the Game Macros plugin hears your macros, wiggle,
/// auto-run and "stop", and nothing else. The two are kept apart because TACCO reads the game's telemetry and
/// Game Macros never does (Cloud Imperium's developer terms cover tools that connect to the game).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope { #[default] Tacco, Macros }

/// The command in what you said, if any, for the plugin that is listening.
pub fn parse_in(said: &str, macros: &[Macro], scope: Scope) -> Option<Command> {
    match scope {
        Scope::Tacco => parse(said),
        Scope::Macros => parse_macro_command(said, macros),
    }
}

/// Game Macros: your macros first (so your own phrase wins), then wiggle, auto-run, auto-walk and stop.
pub fn parse_macro_command(said: &str, macros: &[Macro]) -> Option<Command> {
    let t = normalize(said);
    if t.is_empty() {
        return None;
    }
    for m in macros {
        if has(&t, &m.phrase) {
            return Some(Command::Hands(Job::Run(m.steps.clone()), None));
        }
    }
    let on_off = |name: &[&str]| -> Option<bool> {
        for n in name {
            if has(&t, &format!("{n} on")) || has(&t, &format!("start {n}")) || has(&t, &format!("{n} start")) { return Some(true); }
            if has(&t, &format!("{n} off")) || has(&t, &format!("stop {n}")) || has(&t, &format!("{n} stop")) { return Some(false); }
        }
        None
    };
    if let Some(on) = on_off(&["wiggle", "wiggling"]) {
        return Some(Command::Hands(Job::Wiggle(on), Some(if on { "Wiggle on" } else { "Wiggle off" }.into())));
    }
    if let Some(on) = on_off(&["auto run", "autorun", "auto running"]) {
        return Some(Command::Hands(Job::AutoRun(on.then_some(true)), Some(if on { "Auto-run on" } else { "Auto-run off" }.into())));
    }
    if let Some(on) = on_off(&["auto walk", "autowalk", "auto walking"]) {
        return Some(Command::Hands(Job::AutoRun(on.then_some(false)), Some(if on { "Auto-walk on" } else { "Auto-walk off" }.into())));
    }
    stop(&t)
}

fn stop(t: &str) -> Option<Command> {
    matches!(t, "stop" | "stop all" | "stop everything" | "cancel" | "halt" | "stop macro").then(|| Command::Hands(Job::Stop, Some("Stopped".into())))
}

/// TACCO: ship commands (speed, limiter, mining RS, targets, stop, game actions).
pub fn parse(said: &str) -> Option<Command> {
    let t = normalize(said);
    if t.is_empty() {
        return None;
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    // "set speed 150", "speed to 150", "set velocity to 80"
    for (i, w) in words.iter().enumerate() {
        if matches!(*w, "speed" | "velocity") {
            let rest = &words[i + 1..];
            let rest = if rest.first() == Some(&"to") { &rest[1..] } else { rest };
            if let Some(n) = rest.first().and_then(|n| n.parse::<f64>().ok()) {
                if (1.0..=2000.0).contains(&n) {
                    return Some(Command::Hands(Job::Speed(n), None));
                }
            }
        }
    }
    // "limiter quarter", "limiter half", "limiter 40 percent", "limiter full"
    if let Some(i) = words.iter().position(|w| *w == "limiter") {
        let rest = words[i + 1..].join(" ");
        let rest = rest.strip_prefix("to ").unwrap_or(&rest);
        // Numbers are digits by now: "three quarters" reads "3 quarters".
        let rest = rest.strip_prefix("a ").or_else(|| rest.strip_prefix("1 ")).unwrap_or(rest);
        let share = if rest.starts_with("3 quarter") { Some(0.75) }
            else if rest.starts_with("quarter") { Some(0.25) }
            else if rest.starts_with("half") { Some(0.5) }
            else if rest.starts_with("full") || rest.starts_with("max") { Some(1.0) }
            else if rest.starts_with("min") { Some(0.0) }
            else { rest.split_whitespace().next().and_then(|n| n.parse::<f64>().ok()).filter(|n| (0.0..=100.0).contains(n)).map(|n| n / 100.0) };
        if let Some(s) = share {
            return Some(Command::Hands(Job::Limiter(s), None));
        }
    }
    // "rs 6340", "r s 6340", "signature 19200", or the number alone
    if let Some(n) = super::mining::asked(&t) {
        return Some(Command::Rs(n));
    }
    // "next hostile", "cycle friendlies", "next target", "target the cutlass black"
    for (words_said, kind) in [(&["hostile", "hostiles", "enemy", "enemies"][..], Kind::Hostile), (&["friendly", "friendlies", "friend"][..], Kind::Friendly), (&["attacker", "attackers"][..], Kind::Attacker)] {
        for w in words_said {
            if has(&t, &format!("next {w}")) || has(&t, &format!("cycle {w}")) || has(&t, &format!("target next {w}")) {
                return Some(Command::Hands(Job::NextTarget(kind), None));
            }
        }
    }
    if has(&t, "next target") || has(&t, "cycle targets") {
        return Some(Command::Hands(Job::NextTarget(Kind::Hostile), None));
    }
    if let Some(i) = words.iter().position(|w| *w == "target") {
        let mut rest = &words[i + 1..];
        while rest.first().is_some_and(|w| matches!(*w, "the" | "a" | "an" | "that")) { rest = &rest[1..]; }
        if !rest.is_empty() {
            let name = rest.join(" ");
            return Some(Command::Hands(Job::Target(name.clone()), Some(format!("Looking for the {name}"))));
        }
    }
    if let Some(c) = stop(&t) {
        return Some(c);
    }
    for (phrases, action, reply) in ACTIONS {
        if phrases.iter().any(|p| has(&t, p)) {
            return Some(Command::Action(action, reply));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::copilot::macros::{parse_macros, Step};

    #[test]
    fn numbers_said_as_words_become_digits() {
        assert_eq!(normalize("Set speed to One Hundred Fifty."), "set speed to 150");
        assert_eq!(normalize("speed one fifty"), "speed 150");
        assert_eq!(normalize("speed two hundred and five"), "speed 205");
        assert_eq!(normalize("one thousand two hundred fifty"), "1250");
        assert_eq!(normalize("1,250 meters"), "1250 meters");
        assert_eq!(normalize("fifty five"), "55");
        assert_eq!(normalize("Limiter 40%"), "limiter 40 percent");
        assert_eq!(normalize("Gear up!"), "gear up");
    }

    #[test]
    fn targets_by_name_or_by_list() {
        let p = |s: &str| parse(s);
        assert_eq!(p("Target the Cutlass Black."), Some(Command::Hands(Job::Target("cutlass black".into()), Some("Looking for the cutlass black".into()))));
        assert_eq!(p("next hostile"), Some(Command::Hands(Job::NextTarget(Kind::Hostile), None)));
        assert_eq!(p("cycle friendlies"), Some(Command::Hands(Job::NextTarget(Kind::Friendly), None)));
        assert_eq!(p("target next attacker"), Some(Command::Hands(Job::NextTarget(Kind::Attacker), None)));
        assert_eq!(p("next target"), Some(Command::Hands(Job::NextTarget(Kind::Hostile), None)));
        assert_eq!(p("target"), None);
    }

    #[test]
    fn what_pilots_say_becomes_a_command() {
        let p = |s: &str| parse(s);
        assert_eq!(p("Set speed 150"), Some(Command::Hands(Job::Speed(150.0), None)));
        assert_eq!(p("set speed to one hundred fifty."), Some(Command::Hands(Job::Speed(150.0), None)));
        assert_eq!(p("Limiter quarter"), Some(Command::Hands(Job::Limiter(0.25), None)));
        assert_eq!(p("limiter three quarters"), Some(Command::Hands(Job::Limiter(0.75), None)));
        assert_eq!(p("limiter to 40 percent"), Some(Command::Hands(Job::Limiter(0.4), None)));
        assert_eq!(p("Mining mode."), Some(Command::Action("v_set_mining_mode", "Mining mode")));
        assert_eq!(p("switch to nav mode please"), Some(Command::Action("v_master_mode_set_nav", "Navigation mode")));
        assert_eq!(p("SCM mode"), Some(Command::Action("v_master_mode_set_scm", "SCM mode")));
        assert_eq!(p("scanning mode"), Some(Command::Action("v_set_scan_mode", "Scanning mode")));
        assert_eq!(p("Salvage mode"), Some(Command::Action("v_set_salvage_mode", "Salvage mode")));
        assert_eq!(p("engage quantum"), Some(Command::Action("v_toggle_qdrive_engagement", "Engaging quantum")));
        assert_eq!(p("quantum mode"), Some(Command::Action("v_set_quantum_mode", "Quantum mode")));
        assert_eq!(p("Gear up"), Some(Command::Action("v_retract_landing_system", "Gear up")));
        assert_eq!(p("lights off"), Some(Command::Action("v_lights_off", "Lights off")));
        assert_eq!(p("start wiggle"), None, "wiggle and auto-run belong to Game Macros");
        assert_eq!(p("auto run on"), None);
        assert_eq!(p("Stop."), Some(Command::Hands(Job::Stop, Some("Stopped".into()))));
        assert_eq!(p("RS 6340"), Some(Command::Rs(6340)));
        assert_eq!(p("R S six thousand three hundred forty"), Some(Command::Rs(6340)));
        assert_eq!(p("what's the weather"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn game_macros_hears_only_macros_wiggle_auto_run_and_stop() {
        let p = |s: &str| parse_macro_command(s, &[]);
        assert_eq!(p("start wiggle"), Some(Command::Hands(Job::Wiggle(true), Some("Wiggle on".into()))));
        assert_eq!(p("auto run on"), Some(Command::Hands(Job::AutoRun(Some(true)), Some("Auto-run on".into()))));
        assert_eq!(p("stop auto walk"), Some(Command::Hands(Job::AutoRun(None), Some("Auto-walk off".into()))));
        assert_eq!(p("Stop."), Some(Command::Hands(Job::Stop, Some("Stopped".into()))));
        for ship in ["set speed 150", "gear up", "next hostile", "RS 6340", "limiter half"] {
            assert_eq!(p(ship), None, "{ship}");
        }
    }

    #[test]
    fn your_macros_come_first_and_nothing_destructive_is_ever_sent() {
        let (m, _) = parse_macros("mining mode: press m\n");
        let press_m = Some(Command::Hands(Job::Run(vec![Step::Press(crate::views::copilot::keys::parse("m").unwrap())]), None));
        assert_eq!(parse_in("Mining mode", &m, Scope::Macros), press_m);
        assert_eq!(parse_in("Mining mode", &m, Scope::Tacco), Some(Command::Action("v_set_mining_mode", "Mining mode")), "TACCO never runs macros");
        for (_, action, _) in ACTIONS {
            assert!(!["v_self_destruct", "v_eject", "v_emergency_exit"].contains(action));
        }
    }
}
