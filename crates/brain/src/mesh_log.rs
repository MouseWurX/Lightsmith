// The link log's writer (Bob's link-log.js, Brain Engine patch 0008). When devices share a graphics card, the engine
// on both ends says what the link carried and where the time went ("[link] ..." every ten seconds it is busy, and
// SCUT's own counters as "[scut] ..."). Every such line goes to bob-net-link.log in the data folder (about 1 MB, then
// the older half moves to bob-net-link.log.1). The logbook gets the short ones: which link each card is on and why,
// and at most one summary a minute. mesh.rs `tail_link_log` reads it back for Settings.

use crate::mesh::LINK_LOG;
use crate::{js, zone};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

const MOST: u64 = 1_000_000;
const SAY_MS: i64 = 60_000;

pub type Say = Box<dyn Fn(&str) + Send>;

pub struct LinkLog {
    /// "borrowed card" (this device's engine, talking to a lent card) or "lent card" (this device's card server).
    who: &'static str,
    file: PathBuf,
    zone: String,
    say: Say,
    rest: String,
    said: Option<i64>,
    setups: HashMap<String, i64>,
}

/// The time as the logbook writes it, with seconds, in the app's own time zone.
fn stamp(zone_name: &str, ms: i64) -> String {
    let local = zone::local_ms(zone_name, ms);
    let (y, mo, d, h, mi) = zone::civil(local);
    format!("{y}-{mo:02}-{d:02} {h:02}:{mi:02}:{:02}", local.div_euclid(1000).rem_euclid(60))
}

/// One line of the engine's output as ("link" or "scut", its words), or None.
pub fn link_line(line: &str) -> Option<(&'static str, String)> {
    let mut plain = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find("\x1b[") {
        plain.push_str(&rest[..i]);
        let tail = rest[i + 2..].trim_start_matches(|c: char| c.is_ascii_digit() || c == ';');
        rest = tail.strip_prefix(|c: char| c.is_ascii_alphabetic()).unwrap_or(tail);
    }
    plain.push_str(rest);
    let (at, kind) = [("[link]", "link"), ("[scut]", "scut")].iter().filter_map(|(t, k)| plain.find(t).map(|i| (i, *k))).min()?;
    let text = js::slice(plain[at + 6..].trim(), 1200);
    (!text.is_empty()).then_some((kind, text))
}

fn is_setup(t: &str) -> bool {
    crate::agent::jsre::test(r"connected over|SCUT on\b|SCUT stays off|SCUT is off|staying on TCP|usual link|^tuned: |self-tuning is on", "i", t)
}
fn is_summary(t: &str) -> bool {
    crate::agent::jsre::test(r"\d s( \(closing\))?: \d+ messages", "", t)
}

impl LinkLog {
    /// `say` puts a line in the logbook.
    pub fn new(cfg: &Value, data_dir: &std::path::Path, who: &'static str, say: Say) -> Self {
        let zone = cfg.get("timeZone").and_then(Value::as_str).unwrap_or("UTC").to_string();
        LinkLog { who, file: data_dir.join(LINK_LOG), zone, say, rest: String::new(), said: None, setups: HashMap::new() }
    }

    /// A piece of the engine's output, as it comes.
    pub fn feed(&mut self, piece: &str) {
        self.feed_at(piece, js::now_ms() as i64);
    }

    fn feed_at(&mut self, piece: &str, now: i64) {
        self.rest.push_str(piece);
        while let Some(i) = self.rest.find('\n') {
            let line: String = self.rest.drain(..=i).collect();
            if let Some((kind, text)) = link_line(line.trim_end_matches(['\r', '\n'])) {
                self.take(kind, &text, now);
            }
        }
        if self.rest.len() > 4000 {
            let cut = (self.rest.len() - 4000..).find(|i| self.rest.is_char_boundary(*i)).unwrap_or(0);
            self.rest.drain(..cut);
        }
    }

    fn take(&mut self, kind: &str, text: &str, now: i64) {
        if std::fs::metadata(&self.file).is_ok_and(|m| m.len() > MOST) {
            let _ = std::fs::rename(&self.file, format!("{}.1", self.file.display()));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = writeln!(f, "{} {} [{kind}] {text}", stamp(&self.zone, now), self.who);
        }
        let due = |last: Option<i64>| last.is_none_or(|t| now - t >= SAY_MS);
        let say = if is_setup(text) {
            let say = due(self.setups.get(text).copied());
            if self.setups.len() > 50 {
                self.setups.clear();
            }
            if say {
                self.setups.insert(text.to_string(), now);
            }
            say
        } else if kind == "link" && is_summary(text) {
            let say = due(self.said);
            if say {
                self.said = Some(now);
            }
            say
        } else {
            false
        };
        if say {
            (self.say)(&format!("{} link: {}", self.who, js::slice(text, 400)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[test]
    fn link_lines_are_kept_and_the_short_ones_said() {
        let dir = std::env::temp_dir().join(format!("ls-linklog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let said: Arc<Mutex<Vec<String>>> = Arc::default();
        let s = said.clone();
        let mut l = LinkLog::new(&json!({ "timeZone": "UTC" }), &dir, "lent card", Box::new(move |t| s.lock().unwrap().push(t.into())));
        let t0 = 1_790_000_000_000;
        l.feed_at("load x\n\x1b[0m[scut] SCUT on at 400 Mbit/s\r\n0.1 I [link] 10.", t0);
        l.feed_at("0 s: 42 messages, 9 MB\n[scut] SCUT on at 400 Mbit/s\n[link] by command: x\n[link]  \n", t0 + 1000);
        l.feed_at("[link] 10.0 s: 50 messages, 9 MB\n", t0 + 30_000);
        l.feed_at("[link] 10.0 s: 51 messages, 9 MB\n", t0 + 62_000);
        assert_eq!(*said.lock().unwrap(), ["lent card link: SCUT on at 400 Mbit/s", "lent card link: 10.0 s: 42 messages, 9 MB", "lent card link: 10.0 s: 51 messages, 9 MB"]);
        let text = crate::mesh::tail_link_log(&dir, 0.0);
        assert_eq!(text.lines().count(), 6, "{text}");
        assert!(text.lines().next().unwrap().ends_with("lent card [scut] SCUT on at 400 Mbit/s"));
        assert_eq!(stamp("UTC", 0), "1970-01-01 00:00:00");
        // Past a megabyte the log turns over once.
        std::fs::write(dir.join(LINK_LOG), "x".repeat(1_000_001)).unwrap();
        l.feed_at("[link] a\n", t0 + 63_000);
        assert!(dir.join(format!("{LINK_LOG}.1")).exists() && std::fs::metadata(dir.join(LINK_LOG)).unwrap().len() < 100);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
