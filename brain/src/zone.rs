// Wall-clock time in a named time zone (Intl.DateTimeFormat's timeZone), for the lines Bob stamps in his own time:
// the logbook. Node asks ICU; here the zone's TZif file is read from the system's zone folder (/usr/share/zoneinfo,
// or TZDIR), its transitions and its closing POSIX rule (the "slim" files keep only that rule for recent years).
// UTC and its aliases need no file. A zone that can't be read counts as UTC; Windows has no zone folder, so there
// only UTC zones are exact (unproven in our lab, as we have yet to test other zones on Windows). The system's folder
// is read only once the app said so (`use_system_zones`, from Brain::new on the real computer); tests never read it.

use std::path::{Path, PathBuf};

/// Where the system keeps its zone files (TZDIR when set), or None (Windows).
pub fn zone_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("TZDIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    ["/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo"].iter().map(PathBuf::from).find(|p| p.is_dir())
}

fn is_utc(zone: &str) -> bool {
    matches!(zone, "" | "UTC" | "Etc/UTC" | "GMT" | "Etc/GMT" | "Etc/Universal" | "Universal" | "Zulu" | "Etc/Zulu" | "UCT" | "Etc/UCT" | "GMT0" | "Etc/GMT0" | "Etc/GMT+0" | "Etc/GMT-0" | "Greenwich" | "Etc/Greenwich")
}

/// The zone's offset from UTC (milliseconds, east positive) at a moment, or None when its file can't be read.
pub fn offset_ms(zone: &str, utc_ms: i64, dir: Option<&Path>) -> Option<i64> {
    if is_utc(zone) {
        return Some(0);
    }
    if zone.contains("..") || zone.starts_with('/') {
        return None;
    }
    let bytes = std::fs::read(dir?.join(zone)).ok()?;
    tzif_offset(&bytes, utc_ms.div_euclid(1000)).map(|s| s * 1000)
}

static SYSTEM: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

/// The real computer's zone folder is used from now on (the app, never a test).
pub fn use_system_zones() {
    let _ = SYSTEM.set(zone_dir());
}

/// The zone's offset (milliseconds) from the system's zone folder, once the app said to use it; None in tests and
/// where the zone can't be read.
pub fn system_offset_ms(zone: &str, utc_ms: i64) -> Option<i64> {
    offset_ms(zone, utc_ms, SYSTEM.get().and_then(|d| d.as_deref()))
}

/// Whether a zone name is one this system knows (Intl's check of a timeZone): UTC names always, others by their
/// file in the zone folder. None where there is no zone folder to ask (tests, Windows).
pub fn known(zone: &str) -> Option<bool> {
    if zone.is_empty() {
        return Some(false);
    }
    if is_utc(zone) {
        return Some(true);
    }
    let dir = SYSTEM.get().and_then(|d| d.as_deref())?;
    Some(offset_ms(zone, 0, Some(dir)).is_some())
}

/// Local milliseconds (UTC plus the zone's offset; UTC when the zone can't be read).
pub fn local_ms(zone: &str, utc_ms: i64) -> i64 {
    utc_ms + offset_ms(zone, utc_ms, SYSTEM.get().and_then(|d| d.as_deref())).unwrap_or(0)
}

fn be32(b: &[u8], at: usize) -> Option<i64> {
    Some(i32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as i64)
}
fn be64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// RFC 8536: the offset (seconds) at a UTC second, from the version 2+ data when there is one, then its footer rule.
pub fn tzif_offset(b: &[u8], t: i64) -> Option<i64> {
    if b.get(0..4)? != b"TZif" {
        return None;
    }
    let counts = |at: usize| -> Option<[usize; 6]> {
        let mut c = [0usize; 6];
        for (i, x) in c.iter_mut().enumerate() {
            *x = be32(b, at + 20 + i * 4)? as usize;
        }
        Some(c)
    };
    let v1 = counts(0)?;
    let v1_len = |c: [usize; 6], w: usize| c[3] * w + c[3] + c[4] * 6 + c[5] + c[2] * (w + 4) + c[1] + c[0];
    let (head, c, w) = if b[4] >= b'2' {
        let at = 44 + v1_len(v1, 4);
        (at, counts(at)?, 8)
    } else {
        (0, v1, 4)
    };
    let [_, _, _, timecnt, typecnt, _] = c;
    let data = head + 44;
    let times = data;
    let idx = times + timecnt * w;
    let types = idx + timecnt;
    let ttinfo = |i: usize| be32(b, types + i * 6);
    let at = |i: usize| if w == 8 { be64(b, times + i * 8) } else { be32(b, times + i * 4) };
    if typecnt == 0 {
        return None;
    }
    let last = if timecnt > 0 { at(timecnt - 1)? } else { i64::MIN };
    if w == 8 && t >= last {
        let footer_at = data + v1_len(c, 8);
        if let Some(rule) = b.get(footer_at..).and_then(|f| f.strip_prefix(b"\n")).and_then(|f| f.split(|x| *x == b'\n').next()).and_then(|f| std::str::from_utf8(f).ok()).filter(|f| !f.is_empty()) {
            if let Some(off) = posix_offset(rule, t) {
                return Some(off);
            }
        }
    }
    // The first transition after t: the type before it applies (before the first, the first standard type).
    let mut ty = None;
    for i in 0..timecnt {
        if at(i)? > t {
            break;
        }
        ty = Some(*b.get(idx + i)? as usize);
    }
    ttinfo(ty.unwrap_or(0))
}

/// A POSIX TZ string's offset at a UTC second ("EST5EDT,M3.2.0,M11.1.0", "<+0530>-5:30", "CET-1CEST,M3.5.0,M10.5.0/3").
pub fn posix_offset(rule: &str, t: i64) -> Option<i64> {
    let mut p = Parser { s: rule.as_bytes(), i: 0 };
    p.name()?;
    let std_off = -p.offset()?;
    if p.done() {
        return Some(std_off);
    }
    p.name()?;
    let dst_off = if p.peek().is_some_and(|c| c == b'+' || c == b'-' || c.is_ascii_digit()) { -p.offset()? } else { std_off + 3600 };
    if p.done() {
        return Some(std_off);
    }
    p.eat(b',')?;
    let (start, start_at) = p.date_rule()?;
    p.eat(b',')?;
    let (end, end_at) = p.date_rule()?;
    let year = year_of(t + std_off);
    let on = |y: i64| -> (i64, i64) {
        // Each change is given in the local time that was in force before it.
        (start.day_of(y) * 86_400 + start_at - std_off, end.day_of(y) * 86_400 + end_at - dst_off)
    };
    let (s, e) = on(year);
    let dst = if s < e { t >= s && t < e } else { !(t >= e && t < s) };
    Some(if dst { dst_off } else { std_off })
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

enum DateRule {
    /// Mm.w.d
    Month(i64, i64, i64),
    /// Jn: 1 to 365, February 29 never counted.
    Julian(i64),
    /// n: 0 to 365, February 29 counted.
    Day(i64),
}

impl DateRule {
    /// Days since 1970 of this rule's day in year y.
    fn day_of(&self, y: i64) -> i64 {
        let jan1 = days_from_civil(y, 1, 1);
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        match *self {
            DateRule::Julian(n) => jan1 + n - 1 + i64::from(leap && n >= 60),
            DateRule::Day(n) => jan1 + n,
            DateRule::Month(m, w, d) => {
                let first = days_from_civil(y, m, 1);
                let wd = (first + 4).rem_euclid(7); // 1970-01-01 was a Thursday
                let mut day = first + (d - wd).rem_euclid(7) + (w - 1) * 7;
                let next = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
                while day >= next {
                    day -= 7;
                }
                day
            }
        }
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn done(&self) -> bool {
        self.i >= self.s.len()
    }
    fn eat(&mut self, c: u8) -> Option<()> {
        (self.peek()? == c).then(|| self.i += 1)
    }
    fn name(&mut self) -> Option<()> {
        if self.peek()? == b'<' {
            let end = self.s[self.i..].iter().position(|c| *c == b'>')?;
            self.i += end + 1;
            return Some(());
        }
        let from = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        (self.i - from >= 3).then_some(())
    }
    fn num(&mut self) -> Option<i64> {
        let from = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[from..self.i]).ok()?.parse().ok()
    }
    /// [+-]hh[:mm[:ss]] in seconds (as written: west of UTC positive).
    fn offset(&mut self) -> Option<i64> {
        let sign = match self.peek()? {
            b'-' => {
                self.i += 1;
                -1
            }
            b'+' => {
                self.i += 1;
                1
            }
            _ => 1,
        };
        let mut secs = self.num()? * 3600;
        if self.eat(b':').is_some() {
            secs += self.num()? * 60;
            if self.eat(b':').is_some() {
                secs += self.num()?;
            }
        }
        Some(sign * secs)
    }
    fn date_rule(&mut self) -> Option<(DateRule, i64)> {
        let r = match self.peek()? {
            b'M' => {
                self.i += 1;
                let m = self.num()?;
                self.eat(b'.')?;
                let w = self.num()?;
                self.eat(b'.')?;
                let d = self.num()?;
                DateRule::Month(m, w, d)
            }
            b'J' => {
                self.i += 1;
                DateRule::Julian(self.num()?)
            }
            _ => DateRule::Day(self.num()?),
        };
        let at = if self.eat(b'/').is_some() { self.offset()? } else { 7200 };
        Some((r, at))
    }
}

/// Howard Hinnant's days_from_civil.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year, month, day, hours and minutes of milliseconds since 1970 (as UTC).
pub fn civil(ms: i64) -> (i64, i64, i64, i64, i64) {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d, rem / 3_600_000, rem / 60_000 % 60)
}

fn year_of(secs: i64) -> i64 {
    civil(secs * 1000).0
}

/// Intl.DateTimeFormat('en-CA', { dateStyle: 'short', timeStyle: 'short', hour12: false }): "2026-12-03, 09:30".
pub fn en_ca_short(zone: &str, utc_ms: i64) -> String {
    let (y, m, d, h, mi) = civil(local_ms(zone, utc_ms));
    format!("{y:04}-{m:02}-{d:02}, {h:02}:{mi:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_rules() {
        // 2026-07-01T12:00Z and 2026-12-03T13:45Z.
        let summer = days_from_civil(2026, 7, 1) * 86_400 + 12 * 3600;
        let winter = days_from_civil(2026, 12, 3) * 86_400 + 13 * 3600 + 45 * 60;
        assert_eq!(posix_offset("EST5EDT,M3.2.0,M11.1.0", summer), Some(-4 * 3600));
        assert_eq!(posix_offset("EST5EDT,M3.2.0,M11.1.0", winter), Some(-5 * 3600));
        assert_eq!(posix_offset("CET-1CEST,M3.5.0,M10.5.0/3", summer), Some(2 * 3600));
        assert_eq!(posix_offset("<+0530>-5:30", winter), Some(5 * 3600 + 1800));
        // The southern half: summer across the new year.
        assert_eq!(posix_offset("AEST-10AEDT,M10.1.0,M4.1.0/3", winter), Some(11 * 3600));
        assert_eq!(posix_offset("AEST-10AEDT,M10.1.0,M4.1.0/3", summer), Some(10 * 3600));
        // The change itself: 2026-03-08 02:00 local in New York is 07:00Z.
        let change = days_from_civil(2026, 3, 8) * 86_400 + 7 * 3600;
        assert_eq!(posix_offset("EST5EDT,M3.2.0,M11.1.0", change - 1), Some(-5 * 3600));
        assert_eq!(posix_offset("EST5EDT,M3.2.0,M11.1.0", change), Some(-4 * 3600));
    }

    /// A slim version 2 file made here: one transition, then the footer rule.
    fn slim(rule: &str) -> Vec<u8> {
        let mut b = Vec::new();
        let header = |b: &mut Vec<u8>, timecnt: u32, typecnt: u32, charcnt: u32| {
            b.extend_from_slice(b"TZif2");
            b.extend_from_slice(&[0; 15]);
            for n in [0u32, 0, 0, timecnt, typecnt, charcnt] {
                b.extend_from_slice(&n.to_be_bytes());
            }
        };
        header(&mut b, 0, 1, 4);
        b.extend_from_slice(&0i32.to_be_bytes());
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(b"UTC\0");
        header(&mut b, 1, 2, 8);
        b.extend_from_slice(&0i64.to_be_bytes());
        b.push(1);
        b.extend_from_slice(&(-5 * 3600i32).to_be_bytes());
        b.extend_from_slice(&[1, 0]);
        b.extend_from_slice(&(-4 * 3600i32).to_be_bytes());
        b.extend_from_slice(&[0, 4]);
        b.extend_from_slice(b"EDT\0EST\0");
        b.push(b'\n');
        b.extend_from_slice(rule.as_bytes());
        b.push(b'\n');
        b
    }

    #[test]
    fn tzif_files() {
        let b = slim("EST5EDT,M3.2.0,M11.1.0");
        let winter = days_from_civil(2026, 12, 3) * 86_400;
        assert_eq!(tzif_offset(&b, winter), Some(-5 * 3600));
        assert_eq!(tzif_offset(&b, -10), Some(-5 * 3600));
        let dir = std::env::temp_dir().join(format!("ls-zone-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Test")).unwrap();
        std::fs::write(dir.join("Test").join("Zone"), &b).unwrap();
        assert_eq!(offset_ms("Test/Zone", winter * 1000, Some(&dir)), Some(-5 * 3_600_000));
        assert_eq!(offset_ms("Test/None", 0, Some(&dir)), None);
        assert_eq!(offset_ms("../x", 0, Some(&dir)), None);
        assert_eq!(offset_ms("Etc/UTC", 0, None), Some(0));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(en_ca_short("UTC", (days_from_civil(2026, 12, 3) * 86_400 + 5 * 60) * 1000), "2026-12-03, 00:05");
    }
}
