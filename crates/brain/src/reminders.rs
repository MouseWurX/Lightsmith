// Reminders: the file the reminders tool keeps (inn/bob/reminders.json), how a repeating one moves on (tools.js
// REPEATS, firstRepeat, nextRepeat, moveOn), and the timer that pops due ones up (brain.js checkReminders).
//
// The file is read, changed and saved as one step (saving::one_writer, item 231), so Bob's Node brain and this one
// can share it: whichever takes a due reminder first pops it, never both.
//
// The timer looks every 15 seconds while the chat desk runs (Brain::desk). A due reminder goes out as a `reminder`
// event on /api/events: { type, text, local, every?, urgent?, phone?, quiet }. A one-off reminder is gone after; a
// repeating one moves on to its next time after now, in the wall-clock time it was set in (9:00 stays 9:00 across a
// change of clocks), month ends sticking to the last day.

use crate::days;
use crate::js;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// tools.js REPEATS: what `every` may say.
pub const REPEATS: &[&str] = &["day", "weekday", "weekend", "week", "2 weeks", "month", "year"];

/// How often the timer looks (brain.js: setInterval 15000).
pub const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

pub fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("reminders.json")
}

/// A wall-clock time, YYYY-MM-DDTHH:mm (tools.js partsOf).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Parts {
    y: i64,
    mo: i64,
    d: i64,
    h: i64,
    mi: i64,
}

fn parts_of(local: &str) -> Option<Parts> {
    let m = crate::agent::jsre::first(r"^(\d{4})-(\d{2})-(\d{2})[T ](\d{1,2}):(\d{2})", "", local)?;
    let n = |i: usize| m[i].clone().map(|x| x.1).unwrap_or_default().parse::<i64>().unwrap_or(0);
    Some(Parts { y: n(1), mo: n(2), d: n(3), h: n(4), mi: n(5) })
}

fn local_of(p: Parts) -> String {
    format!("{}-{:02}-{:02}T{:02}:{:02}", p.y, p.mo, p.d, p.h, p.mi)
}

/// Days since 1970-01-01 for a day of the calendar, rolling a day or month out of range over as Date.UTC does.
fn days_from(y: i64, mo: i64, d: i64) -> i64 {
    let (y, mo) = (y + (mo - 1).div_euclid(12), (mo - 1).rem_euclid(12) + 1);
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + d - 1
}

fn from_days(n: i64) -> (i64, i64, i64) {
    let l = days::split(n * 86_400_000, 0);
    (l.y, l.mo + 1, l.d)
}

/// 0 is Sunday (getUTCDay).
fn weekday_of(p: Parts) -> i64 {
    (days_from(p.y, p.mo, p.d) + 4).rem_euclid(7)
}

fn days_in(y: i64, mo: i64) -> i64 {
    days_from(y, mo + 1, 1) - days_from(y, mo, 1)
}

fn add_days(p: Parts, n: i64) -> Parts {
    let (y, mo, d) = from_days(days_from(p.y, p.mo, p.d) + n);
    Parts { y, mo, d, ..p }
}

fn fits(p: Parts, every: &str) -> bool {
    match every {
        "weekday" => ![0, 6].contains(&weekday_of(p)),
        "weekend" => [0, 6].contains(&weekday_of(p)),
        _ => true,
    }
}

/// tools.js firstRepeat: the first time for a weekday or weekend reminder is the first such day from the time asked.
pub fn first_repeat(local: &str, every: &str) -> Option<String> {
    let mut p = parts_of(local)?;
    for _ in 0..7 {
        if fits(p, every) {
            break;
        }
        p = add_days(p, 1);
    }
    Some(local_of(p))
}

/// tools.js nextRepeat: the time after `local`. `day` is the day of the month it was first set for (31 stays 31
/// after a shorter month).
pub fn next_repeat(local: &str, every: &str, day: Option<i64>) -> Option<String> {
    let p = parts_of(local)?;
    let keep = day.filter(|d| *d != 0).unwrap_or(p.d);
    Some(match every {
        "day" => local_of(add_days(p, 1)),
        "week" => local_of(add_days(p, 7)),
        "2 weeks" => local_of(add_days(p, 14)),
        "weekday" | "weekend" => {
            let mut q = add_days(p, 1);
            for _ in 0..7 {
                if fits(q, every) {
                    break;
                }
                q = add_days(q, 1);
            }
            local_of(q)
        }
        "month" => {
            let (mut y, mut mo) = (p.y, p.mo + 1);
            if mo > 12 {
                mo = 1;
                y += 1;
            }
            local_of(Parts { y, mo, d: keep.min(days_in(y, mo)), ..p })
        }
        "year" => {
            let y = p.y + 1;
            local_of(Parts { y, d: keep.min(days_in(y, p.mo)), ..p })
        }
        _ => return None,
    })
}

/// A wall-clock time read as if it were UTC, in milliseconds (the reminders tool takes off the zone's offset).
pub fn utc_epoch(local: &str) -> Option<i64> {
    let p = parts_of(local)?;
    // Date.UTC rolls a month or day out of range over; a month from 1 to 12 is all the tool lets through.
    if !(1..=12).contains(&p.mo) {
        return None;
    }
    Some(((days_from(p.y, p.mo, p.d) * 24 + p.h) * 60 + p.mi) * 60_000)
}

/// zonedToEpoch: a wall-clock time in a time zone as milliseconds since 1970. The zone's offset (minutes ahead of
/// UTC at a moment) is taken twice, so a change of clocks between the guess and the answer still lands on the hour.
pub fn zoned_to_epoch(local: &str, offset: &dyn Fn(i64) -> Option<i64>) -> Option<i64> {
    let wall = utc_epoch(local)?;
    let guess = wall - offset(wall)? * 60_000;
    Some(wall - offset(guess)? * 60_000)
}

/// tools.js moveOn: a repeating reminder that went off (or was missed while the app was closed) at its next time after
/// now. Gains `day`, the day of the month it keeps to.
pub fn move_on(r: &Value, offset: &dyn Fn(i64) -> Option<i64>, now: i64) -> Value {
    let mut local = js::string_or_empty(r.get("local"));
    let mut at = js::number(r.get("at"));
    let day = r.get("day").map(|d| js::number(Some(d))).filter(|d| d.is_finite() && *d != 0.0).map(|d| d as i64).or_else(|| parts_of(&local).map(|p| p.d));
    let every = js::string_or_empty(r.get("every"));
    for _ in 0..2000 {
        if !(at <= now as f64) {
            break;
        }
        let Some(next) = next_repeat(&local, &every, day) else { break };
        let Some(t) = zoned_to_epoch(&next, offset) else { break };
        local = next;
        at = t as f64;
    }
    let mut out = r.clone();
    if let Some(o) = out.as_object_mut() {
        o.insert("local".into(), json!(local));
        o.insert("at".into(), json!(at as i64));
        o.insert("day".into(), day.map(Value::from).unwrap_or(Value::Null));
    }
    out
}

/// The list as saved: None for a file that isn't a list (Node sets it aside and starts empty).
pub fn load(file: &Path) -> Option<Vec<Value>> {
    match std::fs::read(file) {
        Err(_) => Some(Vec::new()),
        Ok(b) => match serde_json::from_str::<Value>(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}')) {
            Ok(Value::Array(mut a)) => {
                for v in a.iter_mut() {
                    js::normalize(v);
                }
                Some(a)
            }
            _ => None,
        },
    }
}

pub fn save(file: &Path, list: &[Value]) -> std::io::Result<()> {
    crate::saving::save_json(file, &Value::Array(list.to_vec()), 2)
}

/// brain.js checkReminders' change: the due ones taken out (and returned), the repeating ones put back at their next
/// time after the rest. Nothing due: the list as it was.
pub fn take_due(list: &mut Vec<Value>, offset: &dyn Fn(i64) -> Option<i64>, now: i64) -> Vec<Value> {
    let due_now = |r: &Value| js::number(r.get("at")) <= now as f64;
    let due: Vec<Value> = list.iter().filter(|r| due_now(r)).cloned().collect();
    if due.is_empty() {
        return due;
    }
    let keep: Vec<Value> = list.iter().filter(|r| !due_now(r)).cloned().collect();
    let again: Vec<Value> = due.iter().filter(|r| js::truthy(r.get("every"))).map(|r| move_on(r, offset, now)).collect();
    *list = keep.into_iter().chain(again).collect();
    due
}

/// The event a due reminder sends (brain.js checkReminders' broadcast).
pub fn event(r: &Value, phone: bool, quiet: bool) -> Value {
    let mut ev = json!({ "type": "reminder", "text": r.get("text").cloned().unwrap_or(Value::Null), "local": r.get("local").cloned().unwrap_or(Value::Null) });
    if js::truthy(r.get("every")) {
        ev["every"] = r["every"].clone();
    }
    if js::truthy(r.get("urgent")) {
        ev["urgent"] = json!(true);
    }
    if phone {
        ev["phone"] = json!(true);
    }
    ev["quiet"] = json!(quiet);
    ev
}

/// One look: the due reminders taken out of the file (repeating ones moved on) and their events, in the file's order.
/// The file is read first without the lock, as Node does, so a look with nothing due writes nothing.
pub fn check(data_dir: &Path, cfg: &Value, m: &crate::Machine, now: i64) -> Vec<Value> {
    let f = file(data_dir);
    if !load(&f).is_some_and(|l| l.iter().any(|r| js::number(r.get("at")) <= now as f64)) {
        return Vec::new();
    }
    let zone = cfg.get("timeZone").and_then(Value::as_str).filter(|z| !z.is_empty()).map(str::to_string).unwrap_or_else(|| m.time_zone.clone());
    let offset = |ms: i64| crate::agent::zone_offset(&zone, Some(m), ms).ok();
    let due = crate::saving::one_writer(&f, || {
        let Some(mut list) = load(&f) else { return Vec::new() };
        let due = take_due(&mut list, &offset, now);
        if !due.is_empty() && save(&f, &list).is_err() {
            // Not saved: nothing pops up, so nothing is lost; the next look tries again.
            return Vec::new();
        }
        due
    });
    let phone = cfg.pointer("/moreTools/phoneReminders") == Some(&Value::Bool(true));
    let quiet = crate::routine_run::is_quiet(m, cfg, now);
    due.iter().map(|r| event(r, phone, quiet)).collect()
}

/// The words the logbook keeps for a due reminder (item 248: no chat words, only its length).
pub fn log_line(r: &Value) -> String {
    let n = js::string_or_empty(r.get("text")).encode_utf16().count();
    let every = js::string_or_empty(r.get("every"));
    format!("a reminder came due ({n} characters){}", if every.is_empty() { String::new() } else { format!(", repeats every {every}") })
}

/// Starts the 15-second look for this brain (with the chat desk). It ends when the brain stops.
pub fn start_timer(b: &crate::Brain) {
    let twin = b.twin();
    let loops = b.loops.clone();
    b.loops.spawn("reminders", move || {
        while loops.sleep(LOOK_EVERY) {
            let cfg = twin.cfg();
            let now = js::now_ms() as i64;
            for ev in check(&twin.home.data_dir, &cfg, &twin.machine, now) {
                crate::logbook::log(&cfg, "reminder", &log_line(&ev));
                crate::chat_writes::broadcast(&twin, ev);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTC: &dyn Fn(i64) -> Option<i64> = &|_| Some(0);

    #[test]
    fn repeats_move_on_like_nodes() {
        // 14 March 2026 is a Saturday.
        assert_eq!(first_repeat("2026-03-14T09:00", "weekday").unwrap(), "2026-03-16T09:00");
        assert_eq!(first_repeat("2026-03-16T09:00", "weekend").unwrap(), "2026-03-21T09:00");
        assert_eq!(first_repeat("2026-03-14T09:00", "week").unwrap(), "2026-03-14T09:00");
        assert_eq!(next_repeat("2026-03-13T09:00", "weekday", None).unwrap(), "2026-03-16T09:00");
        assert_eq!(next_repeat("2026-03-15T09:00", "weekend", None).unwrap(), "2026-03-21T09:00");
        assert_eq!(next_repeat("2026-12-31T23:30", "day", None).unwrap(), "2027-01-01T23:30");
        assert_eq!(next_repeat("2026-02-25T08:00", "week", None).unwrap(), "2026-03-04T08:00");
        assert_eq!(next_repeat("2026-02-25T08:00", "2 weeks", None).unwrap(), "2026-03-11T08:00");
        // Month ends stick to the last day, and come back to the 31st.
        assert_eq!(next_repeat("2026-01-31T09:00", "month", None).unwrap(), "2026-02-28T09:00");
        assert_eq!(next_repeat("2026-02-28T09:00", "month", Some(31)).unwrap(), "2026-03-31T09:00");
        assert_eq!(next_repeat("2026-12-31T09:00", "month", None).unwrap(), "2027-01-31T09:00");
        assert_eq!(next_repeat("2028-02-29T09:00", "year", None).unwrap(), "2029-02-28T09:00");
        assert_eq!(next_repeat("2027-02-28T09:00", "year", Some(29)).unwrap(), "2028-02-29T09:00");
        assert_eq!(next_repeat("2026-03-14T09:00", "fortnight", None), None);
    }

    #[test]
    fn a_missed_repeat_lands_on_its_next_time_after_now() {
        let r = json!({ "id": "a", "at": utc_epoch("2026-01-31T09:00").unwrap(), "local": "2026-01-31T09:00", "text": "Rent", "every": "month" });
        let now = utc_epoch("2026-04-02T12:00").unwrap();
        let m = move_on(&r, UTC, now);
        assert_eq!(m["local"], "2026-04-30T09:00");
        assert_eq!(m["at"], json!(utc_epoch("2026-04-30T09:00").unwrap()));
        assert_eq!(m["day"], 31);
        // Keys keep Node's order: the reminder's own, then day.
        assert_eq!(m.as_object().unwrap().keys().collect::<Vec<_>>(), ["id", "at", "local", "text", "every", "day"]);
    }

    #[test]
    fn a_time_in_a_zone_with_a_clock_change() {
        // Edmonton before 2026: UTC-7 in winter, UTC-6 from 8 March 2026 at 2:00.
        let off = |ms: i64| Some(if ms >= utc_epoch("2026-03-08T09:00").unwrap() { -360 } else { -420 });
        assert_eq!(zoned_to_epoch("2026-03-07T09:00", &off), Some(utc_epoch("2026-03-07T16:00").unwrap()));
        assert_eq!(zoned_to_epoch("2026-03-09T09:00", &off), Some(utc_epoch("2026-03-09T15:00").unwrap()));
        // A daily 9:00 stays 9:00 across the change.
        let r = json!({ "at": zoned_to_epoch("2026-03-07T09:00", &off).unwrap(), "local": "2026-03-07T09:00", "text": "Tea", "every": "day" });
        let m = move_on(&r, &off, utc_epoch("2026-03-08T20:00").unwrap());
        assert_eq!(m["local"], "2026-03-09T09:00");
        assert_eq!(m["at"], json!(utc_epoch("2026-03-09T15:00").unwrap()));
    }

    #[test]
    fn due_ones_go_and_repeating_ones_come_back_after_the_rest() {
        let now = utc_epoch("2026-03-14T09:30").unwrap();
        let mut list = vec![
            json!({ "id": "a", "at": now - 60_000, "local": "2026-03-14T09:29", "text": "Once" }),
            json!({ "id": "b", "at": now - 1, "local": "2026-03-14T09:30", "text": "Daily", "every": "day", "urgent": true }),
            json!({ "id": "c", "at": now + 3_600_000, "local": "2026-03-14T10:30", "text": "Later" }),
        ];
        let due = take_due(&mut list, UTC, now);
        assert_eq!(due.iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(list.iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), ["c", "b"]);
        assert_eq!(list[1]["local"], "2026-03-15T09:30");
        assert_eq!(event(&due[1], false, true), json!({ "type": "reminder", "text": "Daily", "local": "2026-03-14T09:30", "every": "day", "urgent": true, "quiet": true }));
        assert_eq!(event(&due[0], true, false), json!({ "type": "reminder", "text": "Once", "local": "2026-03-14T09:29", "phone": true, "quiet": false }));
        assert_eq!(log_line(&due[1]), "a reminder came due (5 characters), repeats every day");
        // Nothing due: nothing changes.
        let before = list.clone();
        assert!(take_due(&mut list, UTC, now).is_empty());
        assert_eq!(list, before);
    }

    #[test]
    fn a_look_pops_due_ones_once_and_saves_the_rest() {
        let d = std::env::temp_dir().join(format!("ls-reminders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut m = crate::Machine::test();
        m.time_zone = "UTC".into();
        let cfg = json!({ "timeZone": "UTC" });
        let now = utc_epoch("2026-03-14T09:30").unwrap();
        save(&file(&d), &[json!({ "id": "a", "at": now - 5, "local": "2026-03-14T09:30", "text": "Stretch", "every": "weekday" }), json!({ "id": "b", "at": now + 60_000, "local": "2026-03-14T09:31", "text": "Later" })]).unwrap();
        let evs = check(&d, &cfg, &m, now);
        assert_eq!(evs, vec![json!({ "type": "reminder", "text": "Stretch", "local": "2026-03-14T09:30", "every": "weekday", "quiet": false })]);
        let left = load(&file(&d)).unwrap();
        assert_eq!(left[1]["local"], "2026-03-16T09:30");
        // A second look at the same time finds nothing new.
        assert!(check(&d, &cfg, &m, now).is_empty());
        // A file that isn't a list is left alone.
        std::fs::write(file(&d), "{}").unwrap();
        assert!(check(&d, &cfg, &m, now).is_empty());
        assert!(!d.join("reminders.json.lock").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
