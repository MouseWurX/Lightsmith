//! Where you are, from the HUD's notifications that the game writes to Game.log: entering or leaving an armistice
//! zone, and entering or leaving monitored space (where the comms network reaches). The telemetry stream carries no
//! location, so this is the only source.
//!
//! The lines look like `... SHUDEvent_OnNotification ... Added notification "Entering Armistice Zone - Combat
//! Prohibited" ...`. Each notification is logged more than once (added, shown, removed), so only "Added" lines count.
//! The wording comes from the voidput/sc-telemetry project's Game.log catalog (MIT), checked there against a PTU
//! build; unproven in our lab, as we have yet to test.
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

/// What the notifications so far say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zones {
    pub armistice: Option<bool>,
    pub comms: Option<bool>,
}

impl Zones {
    /// Takes one log line into account. Returns true if it changed anything.
    pub fn line(&mut self, line: &str) -> bool {
        if !line.contains("Added notification") {
            return false;
        }
        let l = line.to_ascii_lowercase();
        let before = *self;
        if l.contains("entering armistice zone") {
            self.armistice = Some(true);
        } else if l.contains("leaving armistice zone") {
            self.armistice = Some(false);
        } else if l.contains("entered monitored space") || l.contains("monitored space restored") {
            self.comms = Some(true);
        } else if l.contains("exited monitored space") || l.contains("monitored space down") {
            self.comms = Some(false);
        }
        *self != before
    }
}

/// Largest piece of the log read at once; a log longer than this at the start is read from its last part only.
const MAX_READ: u64 = 16 * 1024 * 1024;

/// Follows one Game.log as the game writes it.
pub struct Tail {
    path: PathBuf,
    at: u64,
    /// The end of a line the game hadn't finished writing.
    partial: String,
    pub zones: Zones,
}

impl Tail {
    /// Reads what the log already says (so a session started inside an armistice zone knows it), then follows it.
    pub fn open(path: PathBuf) -> Tail {
        let mut t = Tail { path, at: 0, partial: String::new(), zones: Zones::default() };
        t.poll();
        t
    }

    /// Reads lines added since the last call. Returns true if the zones changed. A log that got shorter is a new game
    /// session: what the old one said is forgotten.
    pub fn poll(&mut self) -> bool {
        let Ok(mut f) = std::fs::File::open(&self.path) else { return false };
        let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
        let before = self.zones;
        if len < self.at {
            self.at = 0;
            self.partial.clear();
            self.zones = Zones::default();
        }
        if len == self.at {
            return self.zones != before;
        }
        let from = self.at.max(len.saturating_sub(MAX_READ));
        if from > self.at { self.partial.clear(); }
        let mut buf = Vec::new();
        if f.seek(SeekFrom::Start(from)).is_err() || f.take(len - from).read_to_end(&mut buf).is_err() {
            return false;
        }
        self.at = from + buf.len() as u64;
        self.partial.push_str(&String::from_utf8_lossy(&buf));
        let done = self.partial.rfind('\n').map_or(0, |i| i + 1);
        let text: String = self.partial.drain(..done).collect();
        for line in text.lines() {
            self.zones.line(line);
        }
        self.zones != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const IN: &str = "<2026-11-20T18:02:11.512Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Entering Armistice Zone - Combat Prohibited\" [12] to queue. New queue size: 1, MissionId: [00000000-0000-0000-0000-000000000000], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]";
    const SHOWN: &str = "<2026-11-20T18:02:11.513Z> [Notice] <SHUDEvent_OnNotification> Displaying notification \"Leaving Armistice Zone - Caution Advised\" [12]";
    const OUT: &str = "<2026-11-20T18:04:40.001Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Leaving Armistice Zone - Caution Advised\" [13] to queue.";
    const COMMS_OFF: &str = "<2026-11-20T18:09:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Exited Monitored Space\" [14] to queue.";
    const COMMS_ON: &str = "<2026-11-20T18:19:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Entered Monitored Space\" [15] to queue.";

    #[test]
    fn only_added_notifications_count() {
        let mut z = Zones::default();
        assert!(z.line(IN));
        assert_eq!(z.armistice, Some(true));
        assert!(!z.line(SHOWN), "a notification shown again changes nothing");
        assert!(!z.line(IN));
        assert!(z.line(OUT) && z.armistice == Some(false));
        assert!(z.line(COMMS_OFF) && z.comms == Some(false));
        assert!(z.line(COMMS_ON) && z.comms == Some(true));
        assert!(!z.line("<2026-11-20T18:20:00.000Z> [Notice] <Something> unrelated"));
    }

    #[test]
    fn game_5_0_lines_end_with_a_colon_and_still_count() {
        // As a 5.0.0 LIVE Game.log writes them (Dec 20, 2026).
        let mut z = Zones::default();
        assert!(z.line("<2026-12-20T09:20:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Entering Armistice Zone - Combat Prohibited: \" [3] to queue. New queue size: 1, MissionId: [..], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]"));
        assert_eq!(z.armistice, Some(true));
        assert!(z.line("<2026-12-20T09:21:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Exited Monitored Space: \" [4] to queue."));
        assert_eq!(z.comms, Some(false));
    }

    #[test]
    fn the_tail_follows_the_log_and_starts_over_with_a_new_one() {
        let dir = std::env::temp_dir().join(format!("tacco-gamelog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Game.log");
        std::fs::write(&log, format!("{IN}\n")).unwrap();
        let mut t = Tail::open(log.clone());
        assert_eq!(t.zones.armistice, Some(true), "what the log said before is known at once");
        assert!(!t.poll());
        // Half a line, then the rest.
        let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        write!(f, "{}", &OUT[..40]).unwrap();
        f.flush().unwrap();
        assert!(!t.poll(), "a line isn't read until it is finished");
        writeln!(f, "{}", &OUT[40..]).unwrap();
        f.flush().unwrap();
        assert!(t.poll());
        assert_eq!(t.zones.armistice, Some(false));
        drop(f);
        // The game restarted: a new, shorter log.
        std::fs::write(&log, format!("{COMMS_OFF}\n")).unwrap();
        assert!(t.poll());
        assert_eq!(t.zones, Zones { armistice: None, comms: Some(false) });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
