//! One message of the game's telemetry stream (`TelemetryStreamResponse`) read into our [`Telemetry`].
//!
//! Field numbers are the game's own (package `sc.game.telemetry.v1`, as extracted from the game and published with
//! notes by the sc-telemetry project, https://github.com/greenygh0st/sc-telemetry). What we rely on from those notes,
//! checked there against a PTU build on 2026-11-20 and unproven in our lab, as we have yet to test:
//! - Each message carries the sections that apply now (on foot: only the player; seated: the ship, weapons and the
//!   player), and each section is a whole snapshot. So a frame here is a whole state, not a change.
//! - proto3 leaves out zero, false and empty, so a missing number inside a present section means 0.
//! - Hull, shields, hydrogen and quantum fuel are 0 to 1; player health is a gauge out of 100, oxygen out of 1.
//! - Instruments with no reading send the largest 32-bit float (altitude in a hangar or in space, radar altitude in
//!   space). Flight instruments: speed 1, altitude 6, radar altitude 7 (meters above the ground), vertical speed 8,
//!   heading 10. Units of vertical speed are inferred as meters per second, and its sign (negative going down) is our
//!   assumption until a recording shows it.
//! - Since game 5.0 the schema is published by Cloud Imperium (Star Citizen SDK, types.proto, package
//!   sc.game.telemetry.v1); every field number used here was checked against it on 2026-12-20 and is unchanged.
//!   5.0 adds the armistice zone to the player's location (ActorState 2, location 6, armistice_zone 3), read here.
//! - Hydrogen reads 0 until the engines have power, and quantum fuel reads 0 outside navigation mode, so those two
//!   are reported only when they mean something (otherwise every take-off would say "Quantum fuel low").
use super::pb::{self, Val};
use crate::views::copilot::feed::Telemetry;
use serde_json::Value;
use std::collections::HashMap;

/// The cockpit warning lights, in the game's field order, with the names callout rules use.
pub const LIGHTS: &[&str] = &["power", "weapons", "thrusters", "shields", "cooling", "quantum", "radar", "proximity", "hit", "missile"];

/// Ship names from the game's class names ("ANVL_C8_Pisces" -> "Anvil C8 Pisces"), from the plugin's page data:
/// `"manufacturers": {"ANVL": "Anvil", ...}` and, for names that need more than that, `"ships": {"ANVL_C8_Pisces": "..."}`.
/// Facts live in this lookup data, never in code or a model.
#[derive(Clone, Debug, Default)]
pub struct Names {
    makers: HashMap<String, String>,
    ships: HashMap<String, String>,
}

impl Names {
    pub fn from_data(data: &Value) -> Names {
        let map = |k: &str| -> HashMap<String, String> {
            data.get(k).and_then(Value::as_object).map(|o| {
                o.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.to_ascii_uppercase(), v.trim().to_string()))).collect()
            }).unwrap_or_default()
        };
        Names { makers: map("manufacturers"), ships: map("ships") }
    }

    /// The name to say for a ship. `class` is the game's stable class name; `entity` (its name with an id on the end)
    /// is used only when the class is missing.
    pub fn ship(&self, class: &str, entity: &str) -> Option<String> {
        let raw = if class.trim().is_empty() { strip_id(entity.trim()) } else { class.trim() };
        if raw.is_empty() {
            return None;
        }
        if let Some(n) = self.ships.get(&raw.to_ascii_uppercase()) {
            return Some(n.clone());
        }
        let (code, rest) = raw.split_once('_').unwrap_or(("", raw));
        let rest = rest.replace('_', " ");
        Some(match self.makers.get(&code.to_ascii_uppercase()) {
            Some(maker) if !rest.is_empty() => format!("{maker} {rest}"),
            _ => raw.replace('_', " "),
        })
    }
}

/// "ANVL_C8_Pisces_877337163233" -> "ANVL_C8_Pisces".
fn strip_id(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => name,
    }
}

/// A reading, or None for the game's "no reading" value and anything not a number.
fn reading(v: f32) -> Option<f64> {
    (v.is_finite() && v.abs() < 3.0e38).then_some(f64::from(v))
}

fn pct(v: f32) -> Option<f64> { reading(v).map(|v| (v * 100.0).clamp(0.0, 100.0)) }

/// A gauge (current and max) as a percentage; None when max is 0 or missing.
fn gauge(b: &[u8]) -> Option<f64> {
    let (mut cur, mut max) = (0.0f32, 0.0f32);
    for (n, v) in pb::fields(b) {
        match n {
            1 => cur = v.as_f32().unwrap_or(0.0),
            2 => max = v.as_f32().unwrap_or(0.0),
            _ => {}
        }
    }
    let (cur, max) = (reading(cur)?, reading(max)?);
    (max > 0.0).then(|| (cur / max * 100.0).clamp(0.0, 100.0))
}

/// Reads one stream message. Err only when the message itself is damaged.
pub fn frame(msg: &[u8], names: &Names) -> Result<Telemetry, String> {
    let mut t = Telemetry::default();
    let mut f = pb::fields(msg);
    for (n, v) in f.by_ref() {
        let Some(b) = v.as_bytes() else { continue };
        match n {
            3 => {
                // VehicleFrame { reserved 1; VehicleState state = 2; }
                for (n, v) in pb::fields(b) {
                    if let (2, Some(s)) = (n, v.as_bytes()) {
                        vehicle(s, names, &mut t);
                    }
                }
            }
            4 => weapons(b, &mut t),
            6 => actor(b, &mut t),
            _ => {} // events, force feedback and turret: not used yet
        }
    }
    if f.broken {
        return Err("a telemetry message was damaged".into());
    }
    Ok(t)
}

fn vehicle(b: &[u8], names: &Names, t: &mut Telemetry) {
    let (mut name, mut class) = ("", "");
    let mut health = 0.0f32;
    let mut engines: Option<bool> = None;
    let mut nav = false;
    let (mut hydrogen, mut quantum) = (0.0f32, 0.0f32);
    // A number left out is 0 (proto3), so a ship sitting on a pad reads 0, not "no reading".
    t.speed = Some(0.0);
    t.altitude = Some(0.0);
    t.radar_altitude = Some(0.0);
    t.vertical_speed = Some(0.0);
    t.heading = Some(0.0);
    for (n, v) in pb::fields(b) {
        match (n, v) {
            (1, v) => name = v.as_str().unwrap_or(""),
            (2, v) => class = v.as_str().unwrap_or(""),
            (7, Val::Bytes(a)) => {
                let mut on = Vec::new();
                for (n, v) in pb::fields(a) {
                    // MINOR_FLASHING, MINOR_ON, MAJOR_FLASHING, MAJOR_ON
                    if (3..=6).contains(&v.as_u64().unwrap_or(0)) {
                        if let Some(name) = LIGHTS.get(n as usize - 1) { on.push(name.to_string()); }
                    }
                }
                t.warnings = Some(on);
            }
            (8, Val::Bytes(fl)) => {
                for (n, v) in pb::fields(fl) {
                    match (n, v) {
                        (1, Val::Bytes(st)) => {
                            t.gear_down = None;
                            for (n, v) in pb::fields(st) {
                                if n == 2 {
                                    // RETRACTED 1, DEPLOYING 2, DEPLOYED 3, RETRACTING 4
                                    t.gear_down = match v.as_u64() { Some(2 | 3) => Some(true), Some(1 | 4) => Some(false), _ => None };
                                }
                            }
                        }
                        (3, Val::Bytes(ins)) => {
                            for (n, v) in pb::fields(ins) {
                                match n {
                                    1 => t.speed = v.as_f32().and_then(reading),
                                    6 => t.altitude = v.as_f32().and_then(reading),
                                    7 => t.radar_altitude = v.as_f32().and_then(reading),
                                    8 => t.vertical_speed = v.as_f32().and_then(reading),
                                    10 => t.heading = v.as_f32().and_then(reading),
                                    2 => hydrogen = v.as_f32().unwrap_or(0.0),
                                    3 => quantum = v.as_f32().unwrap_or(0.0),
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            (9, Val::Bytes(p)) => {
                let (mut plants, mut eng) = (false, false);
                for (n, v) in pb::fields(p) {
                    match n {
                        1 => plants = v.as_bool().unwrap_or(false),
                        2 => eng = v.as_bool().unwrap_or(false),
                        _ => {}
                    }
                }
                t.power = Some(plants);
                engines = Some(eng);
            }
            (10, Val::Bytes(s)) => {
                let mut level = 0.0f32;
                for (n, v) in pb::fields(s) {
                    if n == 1 { level = v.as_f32().unwrap_or(0.0); }
                }
                t.shield = pct(level);
            }
            (11, v) => health = v.as_f32().unwrap_or(0.0),
            (12, Val::Bytes(m)) => {
                for (n, v) in pb::fields(m) {
                    if n == 1 { nav = v.as_u64() == Some(1); }
                }
            }
            _ => {}
        }
    }
    t.ship = names.ship(class, name);
    t.hull = pct(health);
    if engines == Some(true) { t.hydrogen = pct(hydrogen); }
    if nav { t.quantum = pct(quantum); }
}

fn weapons(b: &[u8], t: &mut Telemetry) {
    let (mut decoys, mut noise) = (0u64, 0u64);
    for (n, v) in pb::fields(b) {
        if let (5, Val::Bytes(c)) = (n, v) {
            let (mut kind, mut amount) = (0, 0);
            for (n, v) in pb::fields(c) {
                match n {
                    1 => kind = v.as_u64().unwrap_or(0),
                    2 => amount = v.as_u64().unwrap_or(0),
                    _ => {}
                }
            }
            match kind { 1 => decoys += amount, 2 => noise += amount, _ => {} }
        }
    }
    t.decoys = Some(decoys as f64);
    t.noise = Some(noise as f64);
}

fn actor(b: &[u8], t: &mut Telemetry) {
    for (n, v) in pb::fields(b) {
        match (n, v) {
            (1, Val::Bytes(vit)) => {
                // A missing gauge is a zero gauge; health at 0 is how the game shows the player is down.
                t.health = Some(0.0);
                for (n, v) in pb::fields(vit) {
                    match (n, v) {
                        (1, Val::Bytes(g)) => t.health = Some(gauge(g).unwrap_or(0.0)),
                        (2, Val::Bytes(g)) => t.oxygen = gauge(g),
                        _ => {}
                    }
                }
            }
            (2, Val::Bytes(st)) => {
                // ActorState { location = 6 { armistice_zone = 3 } }: present location, missing flag = outside.
                for (n, v) in pb::fields(st) {
                    if let (6, Val::Bytes(loc)) = (n, v) {
                        t.armistice = Some(pb::fields(loc).any(|(n, v)| n == 3 && v.as_bool() == Some(true)));
                    }
                }
            }
            (3, Val::Bytes(env)) => {
                t.temperature = Some(0.0);
                for (n, v) in pb::fields(env) {
                    if n == 1 { t.temperature = v.as_f32().and_then(reading); }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::views::copilot::live::pb::write as w;

    pub fn names() -> Names {
        Names::from_data(&serde_json::json!({"manufacturers": {"ANVL": "Anvil", "DRAK": "Drake"}, "ships": {"DRAK_Cutlass_Black": "Cutlass Black"}}))
    }

    /// A seated pilot in a Pisces, the way the game sends it.
    pub fn seated(hull: f32, shield: f32, nav: bool) -> Vec<u8> {
        let mut m = Vec::new();
        w::msg(&mut m, 3, |vf| w::msg(vf, 2, |s| {
            w::bytes(s, 1, b"ANVL_C8_Pisces_877337163233");
            w::bytes(s, 2, b"ANVL_C8_Pisces");
            w::msg(s, 7, |a| { w::uint(a, 1, 1); w::uint(a, 4, 6); w::uint(a, 10, 3); w::uint(a, 5, 2); });
            w::msg(s, 8, |fl| {
                w::msg(fl, 1, |st| w::uint(st, 2, 3));
                w::msg(fl, 3, |i| { w::float(i, 1, 212.5); w::float(i, 2, 0.75); w::float(i, 3, 0.1); w::float(i, 6, f32::MAX); w::float(i, 7, 120.0); w::float(i, 8, -6.5); w::float(i, 10, 90.0); });
            });
            w::msg(s, 9, |p| { w::uint(p, 1, 1); w::uint(p, 2, 1); });
            w::msg(s, 10, |sh| { w::float(sh, 1, shield); w::floats(sh, 2, &[shield]); });
            w::float(s, 11, hull);
            w::msg(s, 12, |mm| { w::uint(mm, 1, if nav { 1 } else { 2 }); w::uint(mm, 2, 1); });
        }));
        w::msg(&mut m, 4, |wf| {
            w::msg(wf, 4, |ws| { w::bytes(ws, 1, b"KLWE_LaserRepeater_S1_877337163288"); w::uint(ws, 2, 1); });
            w::msg(wf, 5, |c| { w::uint(c, 1, 1); w::uint(c, 2, 48); });
            w::msg(wf, 5, |c| { w::uint(c, 1, 2); w::uint(c, 2, 5); });
        });
        w::msg(&mut m, 6, |a| {
            w::msg(a, 1, |v| {
                w::msg(v, 1, |g| { w::float(g, 1, 75.9); w::float(g, 2, 100.0); });
                w::msg(v, 2, |g| { w::float(g, 1, 1.0); w::float(g, 2, 1.0); });
            });
            w::msg(a, 3, |e| w::float(e, 1, 21.0));
        });
        m
    }

    #[test]
    fn a_seated_pilot_reads_as_percentages_and_names() {
        let t = frame(&seated(0.5, 1.0, false), &names()).unwrap();
        assert_eq!(t.ship.as_deref(), Some("Anvil C8 Pisces"));
        assert_eq!((t.hull, t.shield), (Some(50.0), Some(100.0)));
        assert_eq!(t.speed.map(|s| s.round()), Some(213.0));
        assert_eq!(t.hydrogen, Some(75.0), "engines have power");
        assert_eq!(t.quantum, None, "quantum fuel means nothing outside navigation mode");
        assert_eq!((t.gear_down, t.power), (Some(true), Some(true)));
        assert_eq!(t.warnings, Some(vec!["shields".to_string(), "missile".to_string()]), "only minor and major lights count");
        assert_eq!((t.decoys, t.noise), (Some(48.0), Some(5.0)));
        assert_eq!(t.health.map(|h| (h * 10.0).round() / 10.0), Some(75.9));
        assert_eq!((t.oxygen, t.temperature), (Some(100.0), Some(21.0)));
        assert_eq!(t.altitude, None, "the game's no-reading value");
        assert_eq!((t.radar_altitude, t.vertical_speed, t.heading), (Some(120.0), Some(-6.5), Some(90.0)));
        let nav = frame(&seated(1.0, 0.0, true), &names()).unwrap();
        assert_eq!(nav.quantum.map(|q| q.round()), Some(10.0));
        assert_eq!(nav.shield, Some(0.0));
    }

    #[test]
    fn on_foot_only_the_player_is_set_and_zeros_are_left_out() {
        let mut m = Vec::new();
        w::msg(&mut m, 6, |a| { w::msg(a, 1, |v| w::msg(v, 2, |g| w::float(g, 2, 1.0))); });
        let t = frame(&m, &names()).unwrap();
        assert_eq!(t.health, Some(0.0), "a missing health gauge is the downed player's zero");
        assert_eq!(t.oxygen, Some(0.0));
        assert_eq!((t.ship.clone(), t.hull, t.speed, t.decoys), (None, None, None, None));
        let mut v = Vec::new();
        w::msg(&mut v, 3, |vf| w::msg(vf, 2, |s| w::bytes(s, 2, b"DRAK_Cutlass_Black")));
        let t = frame(&v, &names()).unwrap();
        assert_eq!((t.ship.as_deref(), t.hull, t.speed), (Some("Cutlass Black"), Some(0.0), Some(0.0)));
        assert_eq!((t.radar_altitude, t.vertical_speed), (Some(0.0), Some(0.0)), "left-out instruments read 0");
        assert_eq!((t.hydrogen, t.power, t.warnings.clone()), (None, None, None), "sections the game didn't send stay unknown");
    }

    #[test]
    fn ship_names_fall_back_sensibly() {
        let n = names();
        assert_eq!(n.ship("", "MISC_Prospector_12345").as_deref(), Some("MISC Prospector"));
        assert_eq!(n.ship("drak_cutlass_black", "").as_deref(), Some("Cutlass Black"));
        assert_eq!(n.ship("", "").as_deref(), None);
        assert_eq!(strip_id("Seat_Pilot"), "Seat_Pilot");
    }

    #[test]
    fn a_damaged_message_is_an_error_not_a_panic() {
        let mut m = seated(1.0, 1.0, true);
        m.truncate(m.len() / 2);
        assert!(frame(&m, &names()).is_err());
        assert!(frame(&[], &names()).is_ok());
    }

    #[test]
    fn armistice_comes_from_the_players_location_since_5_0() {
        let with = |inside: Option<bool>| {
            let mut m = Vec::new();
            w::msg(&mut m, 6, |a| w::msg(a, 2, |st| {
                w::uint(st, 1, 1);
                if let Some(i) = inside { w::msg(st, 6, |loc| { w::msg(loc, 1, |h| w::bytes(h, 1, b"Stanton")); if i { w::uint(loc, 3, 1); } }); }
            }));
            frame(&m, &names()).unwrap().armistice
        };
        assert_eq!(with(Some(true)), Some(true));
        assert_eq!(with(Some(false)), Some(false), "a location without the flag is outside");
        assert_eq!(with(None), None, "no location, no reading (Game.log still answers)");
    }
}
