//! Layer 1 of the co-pilot: short spoken callouts from simple rules, on the CPU, with no model involved.
//!
//! Rules are data. Each names a condition on the telemetry, the line to say, a cooldown and a priority. The engine
//! adds what makes callouts bearable to listen to:
//! - hysteresis: a rule fires once when its condition starts to hold, and fires again only after the reading has
//!   clearly recovered (past the threshold by the rule's `rearm` margin);
//! - cooldown: a rule stays silent for its cooldown after speaking, however often it re-arms;
//! - quiet start: for the first seconds after the ship changes (or the session starts) nothing is said, and whatever
//!   holds then counts as already known, so sitting down in a damaged ship doesn't set off a burst;
//! - de-duplication: rules that share a `key` (two sources reporting the same thing) speak once within a window.
//!
//! Time is the feed's time (milliseconds), never the wall clock, so a replay or a test gives the same callouts every
//! time.
//!
//! The ideas of cooldowns, quiet start, de-duplication and speakable numbers are adapted from ShipBit's open-source
//! voice-assistant core (https://github.com/ShipBit/wingman-ai, GPL-3.0). This is our own code.
use super::feed::{Telemetry, FLAGS, LISTS, NUMBERS};
use super::speak;
use serde_json::Value;
use std::collections::HashMap;

/// One test on the telemetry.
#[derive(Clone, Debug, PartialEq)]
pub enum Cond {
    Below(String, f64),
    Above(String, f64),
    Is(String, bool),
    Has(String, String),
}

/// What a condition says about the current readings.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    Holds,
    /// Clearly back to normal: the rule may fire again.
    Recovered,
    /// Neither: between the threshold and the re-arm margin.
    Between,
    /// No reading.
    Unknown,
}

impl Cond {
    fn check(&self, s: &Telemetry, rearm: f64) -> Verdict {
        match self {
            Cond::Below(f, x) => match s.number(f) {
                None => Verdict::Unknown,
                Some(v) if v < *x => Verdict::Holds,
                Some(v) if v >= x + rearm => Verdict::Recovered,
                Some(_) => Verdict::Between,
            },
            Cond::Above(f, x) => match s.number(f) {
                None => Verdict::Unknown,
                Some(v) if v > *x => Verdict::Holds,
                Some(v) if v <= x - rearm => Verdict::Recovered,
                Some(_) => Verdict::Between,
            },
            Cond::Is(f, want) => match s.flag(f) {
                None => Verdict::Unknown,
                Some(b) if b == *want => Verdict::Holds,
                Some(_) => Verdict::Recovered,
            },
            Cond::Has(f, name) => match s.list(f) {
                None => Verdict::Unknown,
                Some(l) if l.iter().any(|n| n.eq_ignore_ascii_case(name)) => Verdict::Holds,
                Some(_) => Verdict::Recovered,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// Lowercase letters, digits and "-", up to 40.
    pub id: String,
    /// Every condition must hold.
    pub when: Vec<Cond>,
    /// The line to say, or several to take in turn so a repeated call doesn't sound canned. `{field}` reads a number
    /// ("Hull {hull} percent"); `{field:unit}` adds a unit in words ("{speed:m/s}" -> "two hundred meters per second").
    pub say: Vec<String>,
    pub cooldown_s: f64,
    /// While the condition keeps holding, say it again this often (a reminder such as "Gear still down"). None says
    /// it once until the reading recovers.
    pub repeat_s: Option<f64>,
    /// 0 to 9; higher speaks first.
    pub priority: u8,
    /// How far past the threshold a reading must recover before the rule may fire again.
    pub rearm: f64,
    /// Rules with the same key say the same thing; only one speaks within the de-duplication window (as do rules
    /// whose lines come out word for word the same).
    pub key: String,
}

/// A line the engine wants said.
#[derive(Clone, Debug, PartialEq)]
pub struct Callout {
    pub t: u64,
    pub rule: String,
    pub key: String,
    pub text: String,
    pub priority: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Silence after the ship changes, milliseconds.
    pub quiet_ms: u64,
    /// Same-key callouts within this many milliseconds speak once.
    pub dedup_ms: u64,
}

impl Default for Settings {
    fn default() -> Self { Settings { quiet_ms: 10_000, dedup_ms: 5_000 } }
}

/// The built-in rules, used when the page file brings none and as the base it changes.
/// Field names follow `feed::Telemetry`; they will be checked against the game once there is a recording.
pub const DEFAULTS: &str = r#"[
  {"id":"shield-down","when":{"field":"shield","below":1},"say":"Shields down","cooldown":20,"priority":7,"rearm":10,"key":"shield-all"},
  {"id":"missile-warning","when":{"field":"warnings","has":"missile"},"say":"Missile warning","cooldown":8,"priority":9},
  {"id":"shield-front-down","when":{"field":"shield_front","below":1},"say":"Shields front down","cooldown":20,"priority":6,"rearm":10,"key":"shield-front"},
  {"id":"shield-rear-down","when":{"field":"shield_rear","below":1},"say":"Shields rear down","cooldown":20,"priority":6,"rearm":10,"key":"shield-rear"},
  {"id":"shield-left-down","when":{"field":"shield_left","below":1},"say":"Shields left down","cooldown":20,"priority":5,"rearm":10,"key":"shield-left"},
  {"id":"shield-right-down","when":{"field":"shield_right","below":1},"say":"Shields right down","cooldown":20,"priority":5,"rearm":10,"key":"shield-right"},
  {"id":"hull-50","when":{"field":"hull","below":50},"say":"Hull {hull} percent","cooldown":30,"priority":5,"rearm":5},
  {"id":"hull-30","when":{"field":"hull","below":30},"say":"Hull {hull} percent","cooldown":30,"priority":7,"rearm":5},
  {"id":"hull-15","when":{"field":"hull","below":15},"say":"Hull critical, {hull} percent","cooldown":20,"priority":9,"rearm":5},
  {"id":"quantum-low","when":{"field":"quantum","below":20},"say":"Quantum fuel low","cooldown":120,"priority":4,"rearm":5},
  {"id":"hydrogen-low","when":{"field":"hydrogen","below":20},"say":"Hydrogen low","cooldown":120,"priority":4,"rearm":5},
  {"id":"oxygen-low","when":{"field":"oxygen","below":25},"say":"Oxygen low","cooldown":60,"priority":8,"rearm":5},
  {"id":"health-low","when":{"field":"health","below":40},"say":"Health {health} percent","cooldown":60,"priority":7,"rearm":5},
  {"id":"temperature-high","when":{"field":"temperature","above":45},"say":"Suit temperature high","cooldown":60,"priority":4,"rearm":3},
  {"id":"temperature-low","when":{"field":"temperature","below":-20},"say":"Suit temperature low","cooldown":60,"priority":4,"rearm":3},
  {"id":"gear-down","when":{"field":"gear_down","is":true},"say":"Gear down","cooldown":10,"priority":2},
  {"id":"gear-up","when":{"field":"gear_down","is":false},"say":"Gear up","cooldown":10,"priority":1},
  {"id":"power-off","when":{"field":"power","is":false},"say":"Power off","cooldown":30,"priority":3},
  {"id":"decoys-empty","when":{"field":"decoys","below":1},"say":"Decoys empty","cooldown":60,"priority":3,"rearm":1},
  {"id":"gear-still-down","when":[{"field":"gear_down","is":true},{"field":"radar_altitude","above":40},{"field":"speed","above":30}],"say":["Gear still down","Landing gear is still down","Reminder, gear is down","You're airborne with the gear down"],"cooldown":10,"repeat":30,"priority":4,"rearm":20},
  {"id":"sink-rate","when":[{"field":"vertical_speed","below":-12},{"field":"radar_altitude","below":200}],"say":["Sink rate","Descending too fast","Slow your descent"],"cooldown":3,"repeat":5,"priority":8,"rearm":4},
  {"id":"pull-up","when":[{"field":"vertical_speed","below":-40},{"field":"radar_altitude","below":250}],"say":["Pull up","Terrain, pull up"],"cooldown":2,"repeat":2,"priority":9,"rearm":10,"key":"terrain"},
  {"id":"too-low-terrain","when":[{"field":"radar_altitude","below":40},{"field":"speed","above":120},{"field":"gear_down","is":false}],"say":["Too low, terrain","Terrain, terrain"],"cooldown":3,"repeat":4,"priority":8,"rearm":10,"key":"terrain"},
  {"id":"too-low-gear","when":[{"field":"radar_altitude","below":30},{"field":"gear_down","is":false},{"field":"vertical_speed","below":-2},{"field":"speed","below":60}],"say":["Too low, gear","Gear, gear"],"cooldown":5,"repeat":6,"priority":7,"rearm":10},
  {"id":"gear-overspeed","when":[{"field":"gear_down","is":true},{"field":"speed","above":100}],"say":["Retard","Too fast, gear down","Gear overspeed, slow down"],"cooldown":5,"repeat":10,"priority":6,"rearm":15},
  {"id":"armistice-in","when":{"field":"armistice","is":true},"say":["Entering armistice zone","Armistice zone, combat prohibited"],"cooldown":20,"priority":3},
  {"id":"armistice-out","when":{"field":"armistice","is":false},"say":["Leaving armistice zone","Out of the armistice zone"],"cooldown":20,"priority":3},
  {"id":"comms-in","when":{"field":"comms","is":true},"say":["Comms in range","Back in monitored space"],"cooldown":20,"priority":2},
  {"id":"comms-out","when":{"field":"comms","is":false},"say":["Comms out of range","Leaving monitored space"],"cooldown":20,"priority":3}
]"#;

/// The rules a page file asks for: the built-in ones, changed by `data.callouts` (an entry with a built-in rule's id
/// replaces it, `"off": true` takes it out, a new id adds a rule). Entries that don't make sense are skipped and
/// described in the second list.
pub fn load(data: &Value) -> (Vec<Rule>, Settings, Vec<String>) {
    let defaults: Value = serde_json::from_str(DEFAULTS).expect("built-in rules are valid JSON");
    let mut rules: Vec<Rule> = defaults.as_array().unwrap().iter().map(|v| parse_rule(v).expect("built-in rule")).collect();
    let mut errors = Vec::new();
    match data.get("callouts") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            for (i, v) in a.iter().enumerate() {
                let off = v.get("off").and_then(Value::as_bool) == Some(true);
                if off {
                    match v.get("id").and_then(Value::as_str) {
                        Some(id) => rules.retain(|r| r.id != id),
                        None => errors.push(format!("callout {}: \"id\" must be text", i + 1)),
                    }
                    continue;
                }
                match parse_rule(v) {
                    Ok(r) => match rules.iter_mut().find(|x| x.id == r.id) {
                        Some(x) => *x = r,
                        None => rules.push(r),
                    },
                    Err(e) => errors.push(format!("callout {}: {e}", i + 1)),
                }
            }
        }
        Some(_) => errors.push("\"callouts\" must be a list".into()),
    }
    let mut settings = Settings::default();
    let secs = |k: &str, max: f64| data.get(k).and_then(Value::as_f64).filter(|s| (0.0..=max).contains(s)).map(|s| (s * 1000.0) as u64);
    if let Some(ms) = secs("quiet_seconds", 120.0) { settings.quiet_ms = ms; }
    if let Some(ms) = secs("dedup_seconds", 60.0) { settings.dedup_ms = ms; }
    (rules, settings, errors)
}

fn parse_rule(v: &Value) -> Result<Rule, String> {
    let o = v.as_object().ok_or("must be one JSON object")?;
    let id = o.get("id").and_then(Value::as_str).ok_or("\"id\" must be text")?.to_string();
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err(format!("id \"{id}\" must be 1 to 40 lowercase letters, digits or \"-\""));
    }
    let when = match o.get("when") {
        Some(Value::Array(a)) => a.iter().map(parse_cond).collect::<Result<Vec<_>, _>>()?,
        Some(c @ Value::Object(_)) => vec![parse_cond(c)?],
        _ => return Err(format!("{id}: \"when\" must be a condition or a list of them")),
    };
    if when.is_empty() || when.len() > 4 {
        return Err(format!("{id}: \"when\" needs 1 to 4 conditions"));
    }
    let say: Vec<String> = match o.get("say") {
        Some(Value::String(one)) => vec![one.trim().to_string()],
        Some(Value::Array(a)) if (1..=8).contains(&a.len()) => {
            a.iter().map(|v| v.as_str().map(|t| t.trim().to_string())).collect::<Option<Vec<_>>>().ok_or(format!("{id}: \"say\" must be text or a list of 1 to 8 lines"))?
        }
        _ => return Err(format!("{id}: \"say\" must be text or a list of 1 to 8 lines")),
    };
    for line in &say {
        if line.is_empty() || line.chars().count() > 120 || line.chars().any(char::is_control) {
            return Err(format!("{id}: each line to say must be 1 to 120 characters"));
        }
        check_template(line).map_err(|e| format!("{id}: {e}"))?;
    }
    let num = |k: &str, default: f64, lo: f64, hi: f64| -> Result<f64, String> {
        match o.get(k) {
            None => Ok(default),
            Some(v) => v.as_f64().filter(|n| (lo..=hi).contains(n)).ok_or(format!("{id}: \"{k}\" must be a number from {lo} to {hi}")),
        }
    };
    let cooldown_s = num("cooldown", 30.0, 0.0, 3600.0)?;
    let priority = num("priority", 1.0, 0.0, 9.0)?.round() as u8;
    let rearm = num("rearm", 5.0, 0.0, 1000.0)?;
    let repeat_s = match o.get("repeat") {
        None | Some(Value::Null) => None,
        Some(_) => Some(num("repeat", 0.0, 1.0, 3600.0)?),
    };
    let key = match o.get("key") {
        None => id.clone(),
        Some(k) => k.as_str().filter(|k| !k.is_empty() && k.len() <= 40).ok_or(format!("{id}: \"key\" must be 1 to 40 characters"))?.to_string(),
    };
    Ok(Rule { id, when, say, cooldown_s, repeat_s, priority, rearm, key })
}

fn parse_cond(v: &Value) -> Result<Cond, String> {
    let field = v.get("field").and_then(Value::as_str).ok_or("each condition needs a \"field\"")?.to_string();
    let number = |k: &str| v.get(k).and_then(Value::as_f64);
    let known = |list: &[&str]| list.contains(&field.as_str());
    if let Some(x) = number("below") {
        if known(NUMBERS) || known(FLAGS) { return Ok(Cond::Below(field, x)); }
    } else if let Some(x) = number("above") {
        if known(NUMBERS) || known(FLAGS) { return Ok(Cond::Above(field, x)); }
    } else if let Some(b) = v.get("is").and_then(Value::as_bool) {
        if known(FLAGS) { return Ok(Cond::Is(field, b)); }
    } else if let Some(n) = v.get("has").and_then(Value::as_str) {
        if known(LISTS) { return Ok(Cond::Has(field, n.to_string())); }
    } else {
        return Err(format!("condition on \"{field}\" needs one of \"below\", \"above\", \"is\" or \"has\""));
    }
    Err(format!("\"{field}\" isn't a telemetry field that test works on"))
}

/// Placeholders must name number fields, so a line never says "unknown field".
fn check_template(say: &str) -> Result<(), String> {
    let mut rest = say;
    while let Some(open) = rest.find('{') {
        let close = rest[open..].find('}').ok_or("\"say\" has a \"{\" without a \"}\"")? + open;
        let field = rest[open + 1..close].split(':').next().unwrap_or("");
        if !NUMBERS.contains(&field) {
            return Err(format!("\"say\" reads \"{{{field}}}\", which isn't a number field"));
        }
        rest = &rest[close + 1..];
    }
    Ok(())
}

/// Fills `{field}` and `{field:unit}` with spoken numbers.
pub fn render(say: &str, s: &Telemetry) -> String {
    let mut out = String::new();
    let mut rest = say;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|c| c + open) else { break };
        out.push_str(&rest[..open]);
        let inner = &rest[open + 1..close];
        let (field, unit) = inner.split_once(':').unwrap_or((inner, ""));
        out.push_str(&match s.number(field) {
            Some(v) => speak::quantity(v, unit),
            None => "unknown".to_string(),
        });
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Per-rule memory.
#[derive(Clone, Debug, Default)]
struct Memo {
    /// False once the rule has fired (or was found holding during quiet), until its reading recovers.
    disarmed: bool,
    last_fired: Option<u64>,
    /// Times said, to take the next of several lines.
    count: usize,
}

/// The rules engine. Feed it the readings after every frame with [`Callouts::step`].
#[derive(Clone, Debug)]
pub struct Callouts {
    pub rules: Vec<Rule>,
    pub settings: Settings,
    memo: HashMap<String, Memo>,
    last_said: HashMap<String, u64>,
    /// The ship last seen; the outer None means no step has run yet.
    ship: Option<Option<String>>,
    quiet_until: u64,
}

impl Callouts {
    pub fn new(rules: Vec<Rule>, settings: Settings) -> Self {
        Callouts { rules, settings, memo: HashMap::new(), last_said: HashMap::new(), ship: None, quiet_until: 0 }
    }

    /// Whether `t` is inside a quiet start.
    pub fn quiet(&self, t: u64) -> bool { t < self.quiet_until }

    /// Looks at the readings at time `t` and returns what to say, most urgent first. With `speak` false (callouts
    /// switched off) rules still keep track, so switching on later doesn't announce everything that already holds.
    pub fn step(&mut self, t: u64, s: &Telemetry, speak: bool) -> Vec<Callout> {
        if self.ship.as_ref() != Some(&s.ship) {
            self.ship = Some(s.ship.clone());
            self.quiet_until = t.saturating_add(self.settings.quiet_ms);
        }
        let silent = !speak || self.quiet(t);
        let mut due: Vec<(usize, &Rule)> = Vec::new();
        for (i, r) in self.rules.iter().enumerate() {
            let verdicts: Vec<Verdict> = r.when.iter().map(|c| c.check(s, r.rearm)).collect();
            let memo = self.memo.entry(r.id.clone()).or_default();
            if verdicts.iter().all(|v| *v == Verdict::Holds) {
                if memo.disarmed {
                    // A reminder comes back while the condition holds, but only once it has been said aloud.
                    let again = match (r.repeat_s, memo.last_fired) {
                        (Some(rep), Some(f)) => t >= f.saturating_add((rep * 1000.0) as u64),
                        _ => false,
                    };
                    if !again || silent {
                        continue;
                    }
                    due.push((i, r));
                    continue;
                }
                if silent {
                    memo.disarmed = true;
                    continue;
                }
                let cooling = memo.last_fired.is_some_and(|f| t < f.saturating_add((r.cooldown_s * 1000.0) as u64));
                if !cooling {
                    due.push((i, r));
                }
            } else if verdicts.contains(&Verdict::Recovered) {
                memo.disarmed = false;
            }
        }
        // Most urgent first; equal priority keeps the rules' order.
        due.sort_by(|a, b| b.1.priority.cmp(&a.1.priority).then(a.0.cmp(&b.0)));
        let mut out = Vec::new();
        for (_, r) in due {
            let memo = self.memo.get_mut(&r.id).expect("seen above");
            memo.disarmed = true;
            memo.last_fired = Some(t);
            // The same key, or the very same words, said within the window is said once.
            let text = render(&r.say[memo.count % r.say.len()], s);
            memo.count += 1;
            let (by_key, by_text) = (format!("key:{}", r.key), format!("text:{}", text.to_lowercase()));
            let recent = |k: &str| self.last_said.get(k).is_some_and(|&said| t.saturating_sub(said) < self.settings.dedup_ms);
            if recent(&by_key) || recent(&by_text) {
                continue;
            }
            self.last_said.insert(by_key, t);
            self.last_said.insert(by_text, t);
            out.push(Callout { t, rule: r.id.clone(), key: r.key.clone(), text, priority: r.priority });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn engine(extra: Value) -> Callouts {
        let (rules, settings, errors) = load(&extra);
        assert!(errors.is_empty(), "{errors:?}");
        Callouts::new(rules, settings)
    }

    fn ship(name: &str) -> Telemetry {
        Telemetry { ship: Some(name.into()), hull: Some(100.0), shield_front: Some(100.0), gear_down: Some(false), power: Some(true), ..Default::default() }
    }

    /// Runs past the quiet start with healthy readings.
    fn settled(e: &mut Callouts, s: &Telemetry) -> u64 {
        assert!(e.step(0, s, true).is_empty());
        let t = e.settings.quiet_ms + 1;
        assert!(e.step(t, s, true).is_empty());
        t
    }

    fn said(v: &[Callout]) -> Vec<&str> { v.iter().map(|c| c.text.as_str()).collect() }

    #[test]
    fn the_built_in_rules_load_and_number_about_twenty_five() {
        let (rules, settings, errors) = load(&Value::Null);
        assert!(errors.is_empty());
        assert!((25..=35).contains(&rules.len()), "{}", rules.len());
        assert_eq!(settings, Settings::default());
        assert!(rules.iter().any(|r| r.say == ["Shields front down"]));
    }

    #[test]
    fn a_rule_fires_when_its_condition_starts_to_hold() {
        let mut e = engine(Value::Null);
        let mut s = ship("Cutlass Black");
        let t = settled(&mut e, &s);
        s.shield_front = Some(0.0);
        assert_eq!(said(&e.step(t + 100, &s, true)), ["Shields front down"]);
        s.oxygen = Some(20.0);
        assert_eq!(said(&e.step(t + 200, &s, true)), ["Oxygen low"], "the shield rule already spoke");
    }

    #[test]
    fn lines_read_numbers_as_words() {
        let mut e = engine(Value::Null);
        let mut s = ship("Aurora");
        let t = settled(&mut e, &s);
        s.hull = Some(29.6);
        // Hull fell past 50 and 30 at once: both rules say the same words, so they are said once.
        let out = e.step(t + 1, &s, true);
        assert_eq!(said(&out), ["Hull thirty percent"]);
        assert_eq!(out[0].rule, "hull-30", "the more urgent rule is the one heard");
        let r = render("Speed {speed:m/s}, hull {hull}", &Telemetry { speed: Some(1250.0), hull: Some(7.0), ..Default::default() });
        assert_eq!(r, "Speed one thousand two hundred fifty meters per second, hull seven");
    }

    #[test]
    fn hysteresis_fires_once_and_rearms_only_after_recovery() {
        let mut e = engine(json!({"callouts": [{"id": "hull-50", "off": true}, {"id": "hull-15", "off": true}]}));
        let mut s = ship("Aurora");
        let t = settled(&mut e, &s);
        s.hull = Some(29.0);
        assert_eq!(e.step(t + 1, &s, true).len(), 1);
        // Hovering around the line doesn't repeat it, even long after the cooldown.
        for (i, h) in [31.0, 29.0, 32.0, 28.0, 34.9, 29.0].iter().enumerate() {
            s.hull = Some(*h);
            assert!(e.step(t + 100_000 * (i as u64 + 1), &s, true).is_empty(), "hull {h}");
        }
        // Back to 35 (30 plus the margin of 5) re-arms it.
        s.hull = Some(35.0);
        assert!(e.step(t + 800_000, &s, true).is_empty());
        s.hull = Some(25.0);
        assert_eq!(said(&e.step(t + 900_000, &s, true)), ["Hull twenty five percent"]);
    }

    #[test]
    fn cooldown_holds_a_rearmed_rule_back() {
        let mut e = engine(Value::Null);
        let mut s = ship("Aurora");
        let t = settled(&mut e, &s);
        s.gear_down = Some(true);
        assert_eq!(said(&e.step(t, &s, true)), ["Gear down"]);
        s.gear_down = Some(false);
        assert_eq!(said(&e.step(t + 1_000, &s, true)), ["Gear up"]);
        s.gear_down = Some(true);
        assert!(e.step(t + 2_000, &s, true).is_empty(), "gear down is cooling down for 10 seconds");
        assert!(e.step(t + 9_999, &s, true).is_empty());
        assert_eq!(said(&e.step(t + 10_000, &s, true)), ["Gear down"], "still down when the cooldown ends");
    }

    #[test]
    fn quiet_start_on_a_new_ship() {
        let mut e = engine(Value::Null);
        // You sit down in a damaged ship with the gear down: nothing is said.
        let mut s = ship("Cutlass Black");
        s.hull = Some(20.0);
        s.gear_down = Some(true);
        s.quantum = Some(5.0);
        assert!(e.step(0, &s, true).is_empty());
        assert!(e.step(9_999, &s, true).is_empty());
        // After the quiet start, what held is treated as known: still nothing.
        assert!(e.step(10_000, &s, true).is_empty());
        assert!(!e.quiet(10_000));
        // Something new is said.
        s.oxygen = Some(10.0);
        assert_eq!(said(&e.step(10_050, &s, true)), ["Oxygen low"]);
        // Changing ships starts a new quiet start.
        let mut s2 = ship("Prospector");
        s2.shield_front = Some(0.0);
        assert!(e.step(20_000, &s2, true).is_empty());
        assert!(e.quiet(29_999));
        s2.hydrogen = Some(5.0);
        assert!(e.step(25_000, &s2, true).is_empty(), "silent during the quiet start");
        assert!(e.step(31_000, &s2, true).is_empty(), "and not announced late");
    }

    #[test]
    fn switched_off_callouts_keep_track_without_speaking() {
        let mut e = engine(Value::Null);
        let mut s = ship("Aurora");
        let t = settled(&mut e, &s);
        s.oxygen = Some(10.0);
        assert!(e.step(t + 1, &s, false).is_empty());
        assert!(e.step(t + 2, &s, true).is_empty(), "switching on doesn't announce what already held");
    }

    #[test]
    fn two_sources_reporting_the_same_thing_speak_once() {
        // The ship's shield reading and a HUD warning light both say the front shield is down.
        let mut e = engine(json!({"callouts": [
            {"id": "warning-shield-front", "when": {"field": "warnings", "has": "shield_front_down"}, "say": "Front shield down", "priority": 2, "key": "shield-front"}
        ]}));
        let mut s = ship("Aurora");
        s.warnings = Some(vec![]);
        let t = settled(&mut e, &s);
        s.shield_front = Some(0.0);
        s.warnings = Some(vec!["shield_front_down".into()]);
        let out = e.step(t + 1, &s, true);
        assert_eq!(said(&out), ["Shields front down"], "the higher priority one speaks");
        // The second source arriving a little later is also absorbed by the window.
        let mut e = engine(json!({"callouts": [
            {"id": "warning-shield-front", "when": {"field": "warnings", "has": "SHIELD_FRONT_DOWN"}, "say": "Front shield down", "key": "shield-front"}
        ]}));
        let mut s = ship("Aurora");
        s.warnings = Some(vec![]);
        let t = settled(&mut e, &s);
        s.shield_front = Some(0.0);
        assert_eq!(e.step(t + 1, &s, true).len(), 1);
        s.warnings = Some(vec!["shield_front_down".into()]);
        assert!(e.step(t + 3_000, &s, true).is_empty(), "within five seconds");
        // Outside the window the same key may speak again.
        s.shield_front = Some(50.0);
        s.warnings = Some(vec![]);
        e.step(t + 30_000, &s, true);
        s.warnings = Some(vec!["shield_front_down".into()]);
        assert_eq!(said(&e.step(t + 40_000, &s, true)), ["Front shield down"]);
    }

    #[test]
    fn unknown_readings_neither_fire_nor_rearm() {
        let mut e = engine(Value::Null);
        let mut s = ship("Aurora");
        let t = settled(&mut e, &s);
        s.oxygen = Some(10.0);
        assert_eq!(e.step(t, &s, true).len(), 1);
        s.oxygen = None;
        assert!(e.step(t + 100_000, &s, true).is_empty());
        s.oxygen = Some(10.0);
        assert!(e.step(t + 200_000, &s, true).is_empty(), "a gap in the feed isn't a recovery");
    }

    #[test]
    fn page_file_rules_change_add_and_remove() {
        let (rules, settings, errors) = load(&json!({
            "quiet_seconds": 3,
            "dedup_seconds": 2,
            "callouts": [
                {"id": "gear-up", "off": true},
                {"id": "oxygen-low", "when": {"field": "oxygen", "below": 40}, "say": "Oxygen {oxygen} percent", "cooldown": 5},
                {"id": "fast", "when": [{"field": "speed", "above": 1000}, {"field": "gear_down", "is": true}], "say": "Gear down at {speed:m/s}"},
                {"id": "Bad Id", "when": {"field": "hull", "below": 1}, "say": "x"},
                {"id": "no-field", "when": {"field": "fuel", "below": 1}, "say": "x"},
                {"id": "no-test", "when": {"field": "hull"}, "say": "x"},
                {"id": "wrong-test", "when": {"field": "hull", "is": true}, "say": "x"},
                {"id": "bad-say", "when": {"field": "hull", "below": 1}, "say": "Ship {ship}"},
                {"id": "open-brace", "when": {"field": "hull", "below": 1}, "say": "Hull {hull"},
                {"id": "no-say", "when": {"field": "hull", "below": 1}},
                {"id": "too-slow", "when": {"field": "hull", "below": 1}, "say": "x", "cooldown": 99999},
                "not an object"
            ]
        }));
        assert_eq!(settings, Settings { quiet_ms: 3_000, dedup_ms: 2_000 });
        assert_eq!(errors.len(), 9, "{errors:?}");
        assert!(errors[0].starts_with("callout 4:"));
        assert!(!rules.iter().any(|r| r.id == "gear-up"));
        let ox = rules.iter().find(|r| r.id == "oxygen-low").unwrap();
        assert_eq!((ox.say.as_slice(), ox.cooldown_s), (&["Oxygen {oxygen} percent".to_string()][..], 5.0));
        let fast = rules.iter().find(|r| r.id == "fast").unwrap();
        assert_eq!(fast.when.len(), 2);
        assert_eq!(fast.priority, 1);
        let (_, _, errors) = load(&json!({"callouts": {"id": "x"}}));
        assert_eq!(errors, ["\"callouts\" must be a list"]);
    }

    #[test]
    fn conditions_with_several_tests_need_them_all() {
        let mut e = engine(json!({"callouts": [
            {"id": "fast-gear", "when": [{"field": "speed", "above": 100}, {"field": "gear_down", "is": true}], "say": "Gear down at {speed:m/s}", "rearm": 10},
            {"id": "gear-down", "off": true},
            {"id": "gear-overspeed", "off": true}
        ]}));
        let mut s = ship("Aurora");
        s.speed = Some(50.0);
        let t = settled(&mut e, &s);
        s.gear_down = Some(true);
        assert!(e.step(t + 1, &s, true).iter().all(|c| c.rule != "fast-gear"));
        s.speed = Some(150.0);
        assert_eq!(said(&e.step(t + 2, &s, true)), ["Gear down at one hundred fifty meters per second"]);
    }

    #[test]
    fn gear_left_down_after_take_off_is_called_and_reminded_in_turn() {
        let mut e = engine(Value::Null);
        let mut s = ship("Cutlass Black");
        s.gear_down = Some(true);
        s.radar_altitude = Some(0.0);
        s.speed = Some(0.0);
        let t = settled(&mut e, &s);
        // Lifting off and hovering low says nothing yet.
        s.radar_altitude = Some(10.0);
        assert!(e.step(t + 1_000, &s, true).is_empty());
        s.radar_altitude = Some(80.0);
        s.speed = Some(60.0);
        assert_eq!(said(&e.step(t + 2_000, &s, true)), ["Gear still down"]);
        assert!(e.step(t + 20_000, &s, true).is_empty(), "not before the reminder is due");
        assert_eq!(said(&e.step(t + 32_000, &s, true)), ["Landing gear is still down"], "the next line, in turn");
        // Gear up: quiet until it is down again in flight.
        s.gear_down = Some(false);
        assert_eq!(said(&e.step(t + 33_000, &s, true)), ["Gear up"]);
        assert!(e.step(t + 70_000, &s, true).is_empty());
    }

    #[test]
    fn a_fast_descent_near_the_ground_is_called() {
        let mut e = engine(Value::Null);
        let mut s = ship("Aurora");
        s.radar_altitude = Some(900.0);
        s.vertical_speed = Some(0.0);
        let t = settled(&mut e, &s);
        s.vertical_speed = Some(-30.0);
        assert!(e.step(t + 1_000, &s, true).is_empty(), "high up, a fast descent is fine");
        s.radar_altitude = Some(150.0);
        assert_eq!(said(&e.step(t + 2_000, &s, true)), ["Sink rate"]);
        assert_eq!(said(&e.step(t + 7_000, &s, true)), ["Descending too fast"]);
        s.vertical_speed = Some(-3.0);
        assert!(e.step(t + 12_000, &s, true).is_empty(), "slowed down");
    }

    #[test]
    fn zones_are_announced_on_the_way_in_and_out() {
        let mut e = engine(Value::Null);
        let mut s = ship("Aurora");
        s.armistice = Some(true);
        s.comms = Some(true);
        let t = settled(&mut e, &s);
        s.armistice = Some(false);
        assert_eq!(said(&e.step(t + 1_000, &s, true)), ["Leaving armistice zone"]);
        s.comms = Some(false);
        assert_eq!(said(&e.step(t + 2_000, &s, true)), ["Comms out of range"]);
        s.comms = Some(true);
        s.armistice = Some(true);
        assert_eq!(said(&e.step(t + 30_000, &s, true)), ["Entering armistice zone", "Comms in range"]);
    }

    #[test]
    fn several_lines_and_repeat_are_checked() {
        let bad = |v: Value| { let (_, _, e) = load(&json!({"callouts": [v]})); e };
        assert!(bad(json!({"id": "x", "when": {"field": "hull", "below": 5}, "say": []})).len() == 1);
        assert!(bad(json!({"id": "x", "when": {"field": "hull", "below": 5}, "say": ["ok", "{nope}"]})).len() == 1);
        assert!(bad(json!({"id": "x", "when": {"field": "hull", "below": 5}, "say": "Hull", "repeat": 0})).len() == 1);
        assert!(bad(json!({"id": "x", "when": {"field": "hull", "below": 5}, "say": ["Hull {hull}", "Hull low"], "repeat": 10})).is_empty());
    }

    #[test]
    fn aviation_warnings_near_the_ground() {
        let mut e = engine(Value::Null);
        let mut s = ship("Gladius");
        (s.radar_altitude, s.vertical_speed, s.speed) = (Some(2000.0), Some(0.0), Some(200.0));
        let t = settled(&mut e, &s);
        // Diving at the ground.
        (s.radar_altitude, s.vertical_speed) = (Some(200.0), Some(-60.0));
        assert_eq!(said(&e.step(t + 1_000, &s, true))[0], "Pull up");
        // Low and fast, level.
        (s.radar_altitude, s.vertical_speed) = (Some(20.0), Some(0.0));
        assert_eq!(said(&e.step(t + 10_000, &s, true)), ["Too low, terrain"]);
        // Gear out while still fast.
        (s.radar_altitude, s.gear_down) = (Some(500.0), Some(true));
        assert!(said(&e.step(t + 20_000, &s, true)).contains(&"Retard"));
        // Settling onto the pad with the gear up.
        (s.radar_altitude, s.gear_down, s.speed, s.vertical_speed) = (Some(15.0), Some(false), Some(10.0), Some(-4.0));
        assert!(said(&e.step(t + 30_000, &s, true)).contains(&"Too low, gear"));
    }
}
