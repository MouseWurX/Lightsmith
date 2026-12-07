//! What the game tells us, and where it comes from.
//!
//! The game's telemetry server is undocumented, so the field names here are ours, chosen to be read and written by
//! people. The live reader will map the game's messages onto them once there is a recorded session to build it
//! against. Until then the only feed is [`Replay`]: a recorded (or hand-written) session as JSON lines, one frame per
//! line, `{"t": 1500, "ship": "Cutlass Black", "hull": 87, "shield_front": 100, "gear_down": true}`.
//! `t` is milliseconds since the recording started; every other key is optional and sets that reading.
use serde_json::{Map, Value};
use std::collections::VecDeque;

/// The latest reading of everything. `None` means the game hasn't said (yet).
/// Percentages are 0 to 100, speed is meters per second, temperature is degrees Celsius.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Telemetry {
    // Ship
    pub ship: Option<String>,
    pub hull: Option<f64>,
    /// All shields together (the live game sends this; per-side readings come from recordings).
    pub shield: Option<f64>,
    pub shield_front: Option<f64>,
    pub shield_rear: Option<f64>,
    pub shield_left: Option<f64>,
    pub shield_right: Option<f64>,
    pub shield_top: Option<f64>,
    pub shield_bottom: Option<f64>,
    pub power: Option<bool>,
    /// The warning lights that are on, by name.
    pub warnings: Option<Vec<String>>,
    // Flight
    pub speed: Option<f64>,
    pub hydrogen: Option<f64>,
    pub quantum: Option<f64>,
    pub gear_down: Option<bool>,
    /// Height above sea level, meters (the game sends it only in a planet's atmosphere).
    pub altitude: Option<f64>,
    /// Height above the ground below, meters.
    pub radar_altitude: Option<f64>,
    /// Climb rate, meters per second; negative is descending.
    pub vertical_speed: Option<f64>,
    /// Compass heading, 0 to 360 degrees.
    pub heading: Option<f64>,
    // Where you are (from the HUD's notifications in Game.log)
    /// Inside an armistice zone (combat prohibited).
    pub armistice: Option<bool>,
    /// Inside monitored space, where the comms network reaches.
    pub comms: Option<bool>,
    // Player
    pub health: Option<f64>,
    pub oxygen: Option<f64>,
    pub temperature: Option<f64>,
    // Weapons
    pub weapons_armed: Option<bool>,
    /// Ammunition left across all guns, percent.
    pub ammo: Option<f64>,
    pub missiles: Option<f64>,
    // Countermeasures
    pub decoys: Option<f64>,
    pub noise: Option<f64>,
}

/// Fields that hold a number, as named in frames and callout rules.
pub const NUMBERS: &[&str] = &[
    "hull", "shield", "shield_front", "shield_rear", "shield_left", "shield_right", "shield_top", "shield_bottom", "speed",
    "altitude", "radar_altitude", "vertical_speed", "heading", "hydrogen", "quantum", "health", "oxygen", "temperature", "ammo", "missiles", "decoys", "noise",
];
/// Fields that are on or off.
pub const FLAGS: &[&str] = &["power", "gear_down", "weapons_armed", "armistice", "comms"];
/// Fields that hold a list of names.
pub const LISTS: &[&str] = &["warnings"];

impl Telemetry {
    /// A number field by name; on/off fields read as 1 or 0.
    pub fn number(&self, key: &str) -> Option<f64> {
        if let Some(b) = self.flag(key) {
            return Some(if b { 1.0 } else { 0.0 });
        }
        match key {
            "hull" => self.hull,
            "shield" => self.shield,
            "shield_front" => self.shield_front,
            "shield_rear" => self.shield_rear,
            "shield_left" => self.shield_left,
            "shield_right" => self.shield_right,
            "shield_top" => self.shield_top,
            "shield_bottom" => self.shield_bottom,
            "speed" => self.speed,
            "altitude" => self.altitude,
            "radar_altitude" => self.radar_altitude,
            "vertical_speed" => self.vertical_speed,
            "heading" => self.heading,
            "hydrogen" => self.hydrogen,
            "quantum" => self.quantum,
            "health" => self.health,
            "oxygen" => self.oxygen,
            "temperature" => self.temperature,
            "ammo" => self.ammo,
            "missiles" => self.missiles,
            "decoys" => self.decoys,
            "noise" => self.noise,
            _ => None,
        }
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        match key {
            "power" => self.power,
            "gear_down" => self.gear_down,
            "weapons_armed" => self.weapons_armed,
            "armistice" => self.armistice,
            "comms" => self.comms,
            _ => None,
        }
    }

    pub fn list(&self, key: &str) -> Option<&[String]> {
        match key {
            "warnings" => self.warnings.as_deref(),
            _ => None,
        }
    }

    fn number_slot(&mut self, key: &str) -> Option<&mut Option<f64>> {
        Some(match key {
            "hull" => &mut self.hull,
            "shield" => &mut self.shield,
            "shield_front" => &mut self.shield_front,
            "shield_rear" => &mut self.shield_rear,
            "shield_left" => &mut self.shield_left,
            "shield_right" => &mut self.shield_right,
            "shield_top" => &mut self.shield_top,
            "shield_bottom" => &mut self.shield_bottom,
            "speed" => &mut self.speed,
            "altitude" => &mut self.altitude,
            "radar_altitude" => &mut self.radar_altitude,
            "vertical_speed" => &mut self.vertical_speed,
            "heading" => &mut self.heading,
            "hydrogen" => &mut self.hydrogen,
            "quantum" => &mut self.quantum,
            "health" => &mut self.health,
            "oxygen" => &mut self.oxygen,
            "temperature" => &mut self.temperature,
            "ammo" => &mut self.ammo,
            "missiles" => &mut self.missiles,
            "decoys" => &mut self.decoys,
            "noise" => &mut self.noise,
            _ => return None,
        })
    }

    fn flag_slot(&mut self, key: &str) -> Option<&mut Option<bool>> {
        Some(match key {
            "power" => &mut self.power,
            "gear_down" => &mut self.gear_down,
            "weapons_armed" => &mut self.weapons_armed,
            "armistice" => &mut self.armistice,
            "comms" => &mut self.comms,
            _ => return None,
        })
    }

    /// Takes every reading `update` has; keeps the rest.
    pub fn merge(&mut self, update: &Telemetry) {
        if update.ship.is_some() {
            self.ship = update.ship.clone();
        }
        if update.warnings.is_some() {
            self.warnings = update.warnings.clone();
        }
        for k in NUMBERS {
            if let Some(v) = update.number(k) {
                if let Some(slot) = self.number_slot(k) {
                    *slot = Some(v);
                }
            }
        }
        for k in FLAGS {
            if let Some(v) = update.flag(k) {
                if let Some(slot) = self.flag_slot(k) {
                    *slot = Some(v);
                }
            }
        }
    }
}

/// One recording line for a state at time `t`: every reading that is known, numbers to two decimals.
/// `parse_line(&to_line(t, s))` gives back `s` (within the rounding).
pub fn to_line(t: u64, s: &Telemetry) -> String {
    let mut o = Map::new();
    o.insert("t".into(), Value::from(t));
    if let Some(v) = &s.ship { o.insert("ship".into(), Value::from(v.clone())); }
    if let Some(v) = &s.warnings { o.insert("warnings".into(), Value::from(v.clone())); }
    for k in NUMBERS {
        if let Some(v) = s.number(k).filter(|v| v.is_finite()) {
            o.insert((*k).into(), Value::from((v * 100.0).round() / 100.0));
        }
    }
    for k in FLAGS {
        if let Some(v) = s.flag(k) { o.insert((*k).into(), Value::from(v)); }
    }
    Value::Object(o).to_string()
}

/// One update from a feed: the readings that changed, at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Milliseconds since the session started.
    pub t: u64,
    /// Which part of the game said it ("ship", "hud", ...), when the feed knows.
    pub source: Option<String>,
    pub set: Telemetry,
}

/// Anything that produces frames in time order: the replay now, the game's server later.
pub trait Feed {
    fn next_frame(&mut self) -> Option<Frame>;
}

/// A recorded session, played back frame by frame.
#[derive(Debug, Default)]
pub struct Replay {
    frames: VecDeque<Frame>,
    /// Lines that couldn't be used, with why ("line 4: \"hull\" must be a number").
    pub errors: Vec<String>,
}

/// Longest line read; a real frame is well under 4 KB.
const MAX_LINE: usize = 64 * 1024;

impl Replay {
    /// Reads JSON lines. Good lines become frames; bad lines are skipped and listed in `errors`, so one damaged line
    /// doesn't lose a whole recording. Blank lines are skipped; Windows line ends are fine.
    pub fn parse(text: &str) -> Replay {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut out = Replay::default();
        let mut last_t = 0u64;
        for (i, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line).trim();
            if line.is_empty() {
                continue;
            }
            match parse_line(line) {
                Ok(f) if f.t < last_t => out.errors.push(format!("line {}: \"t\" goes back in time ({} after {last_t})", i + 1, f.t)),
                Ok(f) => {
                    last_t = f.t;
                    out.frames.push_back(f);
                }
                Err(e) => out.errors.push(format!("line {}: {e}", i + 1)),
            }
        }
        out
    }

    pub fn len(&self) -> usize { self.frames.len() }
    pub fn is_empty(&self) -> bool { self.frames.is_empty() }
}

impl Feed for Replay {
    fn next_frame(&mut self) -> Option<Frame> { self.frames.pop_front() }
}

/// One line of a recording.
pub fn parse_line(line: &str) -> Result<Frame, String> {
    if line.len() > MAX_LINE {
        return Err("line is longer than 64 KB".into());
    }
    let v: Value = serde_json::from_str(line).map_err(|_| "isn't valid JSON".to_string())?;
    let o: &Map<String, Value> = v.as_object().ok_or("must be one JSON object")?;
    let t = o.get("t").and_then(Value::as_u64).ok_or("\"t\" must be a whole number of milliseconds, 0 or more")?;
    let mut set = Telemetry::default();
    let mut source = None;
    for (k, v) in o {
        if v.is_null() {
            continue;
        }
        match k.as_str() {
            "t" => {}
            "source" => source = Some(v.as_str().ok_or("\"source\" must be text")?.to_string()),
            "ship" => set.ship = Some(v.as_str().ok_or("\"ship\" must be text")?.trim().to_string()),
            "warnings" => {
                let a = v.as_array().ok_or("\"warnings\" must be a list of names")?;
                let names = a.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<Vec<_>>>();
                set.warnings = Some(names.ok_or("\"warnings\" must be a list of names")?);
            }
            k if FLAGS.contains(&k) => {
                *set.flag_slot(k).expect("listed flag") = Some(v.as_bool().ok_or(format!("\"{k}\" must be true or false"))?);
            }
            k if NUMBERS.contains(&k) => {
                let n = v.as_f64().filter(|n| n.is_finite()).ok_or(format!("\"{k}\" must be a number"))?;
                *set.number_slot(k).expect("listed number") = Some(n);
            }
            // Keys this version doesn't know are left for a newer one.
            _ => {}
        }
    }
    Ok(Frame { t, source, set })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_lines_become_frames_in_order() {
        let text = "{\"t\":0,\"ship\":\"Cutlass Black\",\"hull\":100,\"gear_down\":true}\r\n\r\n{\"t\":50,\"hull\":97.5,\"source\":\"ship\",\"warnings\":[\"fire\"]}\r\n";
        let mut r = Replay::parse(text);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.len(), 2);
        let a = r.next_frame().unwrap();
        assert_eq!(a.t, 0);
        assert_eq!(a.set.ship.as_deref(), Some("Cutlass Black"));
        assert_eq!(a.set.gear_down, Some(true));
        assert_eq!(a.set.speed, None);
        let b = r.next_frame().unwrap();
        assert_eq!((b.t, b.set.hull, b.source.as_deref()), (50, Some(97.5), Some("ship")));
        assert_eq!(b.set.warnings, Some(vec!["fire".to_string()]));
        assert!(r.next_frame().is_none());
    }

    #[test]
    fn bad_lines_are_skipped_and_named() {
        let text = [
            "{\"t\":0,\"hull\":90}",
            "not json",
            "[1,2]",
            "{\"hull\":80}",
            "{\"t\":-5}",
            "{\"t\":10,\"hull\":\"high\"}",
            "{\"t\":20,\"gear_down\":1}",
            "{\"t\":30,\"warnings\":[\"fire\",3]}",
            "{\"t\":40,\"hull\":70,\"brand_new_field\":1}",
            "{\"t\":35,\"hull\":60}",
            "{\"t\":50,\"hull\":null,\"speed\":12}",
        ]
        .join("\n");
        let r = Replay::parse(&text);
        assert_eq!(r.len(), 3, "the first, the one with an unknown key, and the one with a null");
        let lines: Vec<&str> = r.errors.iter().map(|e| e.split(':').next().unwrap()).collect();
        assert_eq!(lines, ["line 2", "line 3", "line 4", "line 5", "line 6", "line 7", "line 8", "line 10"]);
        assert!(r.errors[4].contains("\"hull\" must be a number"));
        assert!(r.errors[7].contains("goes back in time"));
    }

    #[test]
    fn a_state_written_as_a_line_reads_back() {
        let mut s = Telemetry::default();
        s.merge(&parse_line("{\"t\":0,\"ship\":\"Anvil C8 Pisces\",\"hull\":87.123,\"shield\":100,\"gear_down\":true,\"warnings\":[\"missile\"]}").unwrap().set);
        let line = to_line(1500, &s);
        let back = parse_line(&line).unwrap();
        assert_eq!(back.t, 1500);
        assert_eq!(back.set.hull, Some(87.12));
        assert_eq!((back.set.ship, back.set.shield, back.set.gear_down, back.set.speed), (s.ship.clone(), Some(100.0), Some(true), None));
        assert_eq!(back.set.warnings, Some(vec!["missile".to_string()]));
        assert!(!line.contains("speed"), "unknown readings are left out: {line}");
    }

    #[test]
    fn merge_keeps_what_a_frame_doesnt_mention() {
        let mut s = Telemetry::default();
        s.merge(&parse_line("{\"t\":0,\"ship\":\"Aurora\",\"hull\":100,\"power\":true}").unwrap().set);
        s.merge(&parse_line("{\"t\":1,\"hull\":80}").unwrap().set);
        assert_eq!((s.ship.as_deref(), s.hull, s.power), (Some("Aurora"), Some(80.0), Some(true)));
        assert_eq!(s.number("power"), Some(1.0), "a flag reads as a number too");
        assert_eq!(s.number("nothing"), None);
    }
}
