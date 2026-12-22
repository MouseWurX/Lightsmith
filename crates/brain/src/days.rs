// The calendar as Bob's Node brain reads it: local dates and times on the computer's own clock (Date's getDate,
// getHours, new Date(y, m, d, h, min)), and dates in a named zone (Intl.DateTimeFormat with timeZone), worked out
// from the `Machine`, never from the computer the tests run on. Also the fixed tables of the games, Adventure,
// everyday, files, app and rooms reads (data/day-tables.json, from Bob's source by crates/brain/tools/day-tables.mjs).

use crate::js;
use crate::Machine;
use serde_json::Value;

/// data/day-tables.json, read once.
pub fn tables() -> &'static Value {
    static T: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut v: Value = serde_json::from_str(include_str!("../data/day-tables.json")).expect("day-tables.json is valid");
        js::normalize(&mut v);
        v
    })
}

/// A local date and time, as Date's getters give it (month from 0, weekday 0 for Sunday).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Local {
    pub y: i64,
    pub mo: i64,
    pub d: i64,
    pub h: i64,
    pub mi: i64,
    pub s: i64,
    pub ms: i64,
    pub wday: i64,
}

/// Days from 1970-01-01 to a civil date (month 1 to 12; Howard Hinnant's days_from_civil).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day count from 1970-01-01: (year, month 1 to 12, day).
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// The wall clock of a moment shifted by `offset` minutes.
pub fn split(ms: i64, offset: i64) -> Local {
    let t = ms + offset * 60_000;
    let days = t.div_euclid(86_400_000);
    let rem = t.rem_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    Local { y, mo: m - 1, d, h: rem / 3_600_000, mi: rem / 60_000 % 60, s: rem / 1000 % 60, ms: rem % 1000, wday: (days + 4).rem_euclid(7) }
}

/// A local time on the computer's own clock, like `new Date(ms)` read with its local getters.
pub fn local(m: &Machine, ms: i64) -> Local {
    split(ms, (m.local_offset)(ms))
}

/// Wall-clock milliseconds of a date and time as Date.UTC takes it: a month or day out of range rolls over.
pub fn wall_ms(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
    let y = y + mo.div_euclid(12);
    let mo = mo.rem_euclid(12);
    (days_from_civil(y, mo + 1, 1) + d - 1) * 86_400_000 + h * 3_600_000 + mi * 60_000
}

/// `new Date(y, mo, d, h, mi).getTime()` on the computer's own clock. A time that falls in the hour the clocks skip
/// or repeat takes the offset found from the time before the change; unproven in our lab, as we have yet to test it
/// against Node on a computer with summer time.
pub fn from_local(m: &Machine, y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
    let wall = wall_ms(y, mo, d, h, mi);
    let first = (m.local_offset)(wall);
    let second = (m.local_offset)(wall - first * 60_000);
    wall - second * 60_000
}

/// YYYY-MM-DD of a local date.
pub fn ymd(l: &Local) -> String {
    format!("{:04}-{:02}-{:02}", l.y, l.mo + 1, l.d)
}

/// local-zone.js UTCISH: names that mean UTC.
pub fn utcish(zone: &str) -> bool {
    matches!(zone.to_ascii_lowercase().as_str(), "utc" | "etc/utc" | "etc/gmt" | "gmt" | "etc/universal" | "universal" | "zulu" | "etc/zulu" | "etc/gmt+0" | "etc/gmt-0")
}

/// Minutes ahead of UTC in a named zone at `ms` (what Intl.DateTimeFormat's timeZone gives), or None for a zone Rust
/// can't work out yet. The computer's own zone (Machine::time_zone, or no zone at all) reads the computer's clock, a
/// name that means UTC is 0, and Etc/GMT+N and Etc/GMT-N are fixed (their sign the other way round). Any other zone
/// would need the zone rules (tzdata), which Lightsmith does not carry.
pub fn zone_offset(m: &Machine, zone: &str, ms: i64) -> Option<i64> {
    if zone.is_empty() || zone == m.time_zone {
        return Some((m.local_offset)(ms));
    }
    if utcish(zone) {
        return Some(0);
    }
    let rest = zone.strip_prefix("Etc/GMT")?;
    let (sign, n) = match rest.as_bytes().first()? {
        b'+' => (-1, &rest[1..]),
        b'-' => (1, &rest[1..]),
        _ => return None,
    };
    let h: i64 = n.parse().ok().filter(|h: &i64| *h <= 14 && !n.starts_with('0'))?;
    Some(sign * h * 60)
}

/// `new Intl.DateTimeFormat('en-CA', { timeZone, year, month: '2-digit', day: '2-digit' }).format(t)`: YYYY-MM-DD in
/// that zone, or None for a zone Rust can't work out yet (see zone_offset).
pub fn day_in(m: &Machine, zone: &str, ms: i64) -> Option<String> {
    zone_offset(m, zone, ms).map(|o| ymd(&split(ms, o)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_split_and_join_like_javascript() {
        // 2026-03-01T00:30:00Z, a Sunday.
        let t = 1_772_325_000_000;
        let l = split(t, 0);
        assert_eq!((l.y, l.mo, l.d, l.h, l.mi, l.wday), (2026, 2, 1, 0, 30, 0));
        assert_eq!(ymd(&split(t, -60)), "2026-02-28");
        assert_eq!(wall_ms(2026, 2, 0, 0, 30), t - 86_400_000);
        assert_eq!(wall_ms(2025, 14, 1, 0, 30), t);
        let mut m = Machine::test();
        m.local_offset = |_| -420;
        assert_eq!(from_local(&m, 2026, 2, 1, 0, 30), t + 420 * 60_000);
        assert_eq!(local(&m, t).d, 28);
    }

    #[test]
    fn named_zones_are_worked_out_only_when_fixed() {
        let mut m = Machine::test();
        m.time_zone = "America/Edmonton".into();
        m.local_offset = |_| -420;
        let t = 1_772_325_000_000;
        assert_eq!(day_in(&m, "America/Edmonton", t).as_deref(), Some("2026-02-28"));
        assert_eq!(day_in(&m, "", t).as_deref(), Some("2026-02-28"));
        assert_eq!(day_in(&m, "Etc/UTC", t).as_deref(), Some("2026-03-01"));
        assert_eq!(zone_offset(&m, "Etc/GMT+6", t), Some(-360));
        assert_eq!(zone_offset(&m, "Etc/GMT-14", t), Some(840));
        assert_eq!(zone_offset(&m, "Etc/GMT+15", t), None);
        assert_eq!(day_in(&m, "Europe/Berlin", t), None);
    }
}
