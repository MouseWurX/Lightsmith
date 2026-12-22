// Bob's logbook (brain.js log): one line per thing Bob did, "- <date, time> | kind | what", newest at the bottom, in
// inn/logbook.md. The time is en-CA's short date and time in Bob's time zone (cfg.timeZone, as Intl gives it: "2026-
// 12-03, 09:30"); the words are squashed onto one line and cut at 200 characters; a line written inside a chat turn
// ends with " | turn <its id's first 8 word characters>" (turn-log.js turnField). The file starts with its header when
// it isn't there. Writing it never stops what Bob was doing.
//
// A guest chat's words are taken out of every line while its job is around (guestWords, `hush`).

use crate::js;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

pub const HEADER: &str = "# Bob's logbook\n\nEverything Bob did, newest at the bottom.\n\n";

/// turn-log.js turnTag: the turn id's word characters, at most 8.
pub fn turn_tag(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(8).collect()
}

fn hushed() -> &'static Mutex<Vec<(String, String)>> {
    static H: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    &H
}

/// brain.guestWords: a guest chat's message, never to be written in the logbook (the newest 20; kept in memory only).
pub fn hush(job: &str, words: &str) {
    let bit = js::slice(js::trim(&js::squash_space(words)), 24);
    if js::len16(&bit) >= 4 {
        let mut h = hushed().lock().unwrap();
        h.push((job.to_string(), bit));
        let cut = h.len().saturating_sub(20);
        h.drain(..cut);
    }
}

/// The guest chat was left: its words are let go.
pub fn unhush(job: &str) {
    hushed().lock().unwrap().retain(|(j, _)| j != job);
}

/// The line as brain.js log writes it, at `now_ms`.
pub fn line(zone: &str, now_ms: i64, kind: &str, text: &str, turn: Option<&str>) -> String {
    let said = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // JavaScript's \s+ also takes a leading or trailing run to one space.
    let said = match (text.starts_with(char::is_whitespace), text.ends_with(char::is_whitespace) && !said.is_empty()) {
        (true, true) => format!(" {said} "),
        (true, false) => format!(" {said}"),
        (false, true) => format!("{said} "),
        _ => said,
    };
    let said = hushed().lock().unwrap().iter().fold(said, |s, (_, bit)| s.replace(bit.as_str(), "(guest words)"));
    let turn = turn.map(|t| format!(" | turn {}", turn_tag(t))).filter(|_| turn.is_some_and(|t| !t.is_empty())).unwrap_or_default();
    format!("- {} | {kind} | {}{turn}\n", crate::zone::en_ca_short(zone, now_ms), js::slice(&said, 200))
}

pub(crate) fn book(cfg: &Value) -> Option<PathBuf> {
    cfg.get("logbook").and_then(Value::as_str).filter(|p| !p.is_empty()).map(PathBuf::from)
}

fn zone(cfg: &Value) -> String {
    cfg.get("timeZone").and_then(Value::as_str).unwrap_or("UTC").to_string()
}

/// brain.js log, outside a chat turn.
pub fn log(cfg: &Value, kind: &str, text: &str) {
    log_turn(cfg, kind, text, None);
}

/// brain.js log, from inside a chat turn (the line names it).
pub fn log_turn(cfg: &Value, kind: &str, text: &str, turn: Option<&str>) {
    let Some(file) = book(cfg) else { return };
    let l = line(&zone(cfg), js::now_ms() as i64, kind, text, turn);
    let _ = (|| -> std::io::Result<()> {
        if !file.exists() {
            std::fs::write(&file, HEADER)?;
        }
        std::fs::OpenOptions::new().append(true).open(&file)?.write_all(l.as_bytes())
    })();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lines_as_node_writes_them() {
        let at = (crate::zone::days_from_civil(2026, 12, 3) * 86_400 + 9 * 3600 + 30 * 60) * 1000;
        assert_eq!(line("UTC", at, "settings", "bob ->\n  qwen", None), "- 2026-12-03, 09:30 | settings | bob -> qwen\n");
        assert_eq!(line("UTC", at, "queue", " waits ", Some("ab-12_cd34ef")), "- 2026-12-03, 09:30 | queue |  waits  | turn ab12_cd3\n");
        let long = "x".repeat(300);
        assert_eq!(line("UTC", at, "k", &long, None).len(), "- 2026-12-03, 09:30 | k | \n".len() + 200);
    }

    #[test]
    fn the_header_comes_first() {
        let dir = std::env::temp_dir().join(format!("ls-logbook-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("logbook.md");
        let cfg = json!({ "logbook": f.to_string_lossy(), "timeZone": "UTC" });
        log(&cfg, "setup", "Not now");
        log(&cfg, "setup", "again");
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.starts_with(HEADER));
        assert_eq!(t.lines().filter(|l| l.starts_with("- ")).count(), 2);
        assert!(t.ends_with("| setup | again\n"), "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A guest chat's words never reach the logbook, whatever writes the line, until the chat is left.
    #[test]
    fn a_guest_chats_words_stay_out() {
        let dir = std::env::temp_dir().join(format!("ls-logbook-guest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("logbook.md");
        let cfg = json!({ "logbook": f.to_string_lossy(), "timeZone": "UTC" });
        hush("job-guest-1", "Quarterly surprise party");
        log(&cfg, "queue", "waiting: Quarterly surprise party for the office");
        let t = std::fs::read_to_string(&f).unwrap_or_default();
        assert!(!t.contains("Quarterly surprise"), "{t}");
        unhush("job-guest-1");
        log(&cfg, "queue", "waiting: Quarterly surprise party for the office");
        assert!(std::fs::read_to_string(&f).unwrap().contains("Quarterly surprise"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
