// retry.js ErrorTally (item 206): error lines counted per tool per day in <data>/tool-errors.json, the last 30 days,
// counts only. Once a tool fails far more than on its usual day (at least 3 errors and three times its average over
// the days before today on record, up to 7), the logbook says so once a day per tool (brain-asking.js noteToolError).
//
// Node keeps the tally in memory, read once at start, and writes it 5 seconds after a change; the desk here reads it
// when it starts its first count and writes it at each change (same file, same shape).

use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub const TALLY_DAYS: usize = 30;

#[derive(Debug, Default)]
pub struct Tally {
    file: Option<PathBuf>,
    loaded: bool,
    days: Map<String, Value>,
    /// The tools already named today (brain.oddToolSaid): tool and day.
    said: Vec<(String, String)>,
}

impl Tally {
    fn load(&mut self, file: PathBuf) {
        if self.loaded && self.file.as_ref() == Some(&file) {
            return;
        }
        self.days = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
            .and_then(|j| j.get("days").and_then(Value::as_object).cloned())
            .unwrap_or_default();
        self.file = Some(file);
        self.loaded = true;
    }

    fn save(&self) {
        if let Some(f) = &self.file {
            let _ = crate::saving::save_file(f, &json!({ "v": 1, "days": self.days }).to_string());
        }
    }

    fn count(&self, day: &str, tool: &str) -> f64 {
        self.days.get(day).and_then(|r| r.get(tool)).and_then(Value::as_f64).unwrap_or(0.0)
    }

    /// The usual day for this tool: the average over the days before today that are on record (up to 7).
    fn usual(&self, today: &str, tool: &str) -> f64 {
        let mut before: Vec<&String> = self.days.keys().filter(|d| d.as_str() < today).collect();
        before.sort();
        let before = &before[before.len().saturating_sub(7)..];
        if before.is_empty() {
            return 0.0;
        }
        before.iter().map(|d| self.count(d, tool)).sum::<f64>() / before.len() as f64
    }

    /// One more error for `tool` on `day` (the computer's own date, YYYY-MM-DD). Returns the logbook's line when the
    /// tool is failing far more than usual today and that wasn't said yet today.
    pub fn add(&mut self, file: PathBuf, day: &str, tool: &str) -> Option<String> {
        if tool.is_empty() {
            return None;
        }
        self.load(file);
        let n = self.count(day, tool) + 1.0;
        let row = self.days.entry(day.to_string()).or_insert_with(|| json!({}));
        if !row.is_object() {
            *row = json!({});
        }
        row[tool] = json!(n as u64);
        let mut keys: Vec<String> = self.days.keys().cloned().collect();
        keys.sort();
        let keep: Vec<String> = keys[keys.len().saturating_sub(TALLY_DAYS)..].to_vec();
        self.days.retain(|k, _| keep.contains(k));
        self.save();
        let usual = (self.usual(day, tool) * 10.0).round() / 10.0;
        let odd = n >= 3.0 && n >= 3.0 * usual;
        if !odd || self.said.iter().any(|(t, d)| t == tool && d == day) {
            return None;
        }
        self.said.retain(|(t, _)| t != tool);
        self.said.push((tool.to_string(), day.to_string()));
        Some(format!("{tool} has failed {n} times today (usually {} a day); it may have broken after an update", js_num(usual)))
    }
}

/// A number as JavaScript writes it in a template (1, 0.5).
fn js_num(x: f64) -> String {
    if x.fract() == 0.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_failing_more_than_usual_is_named_once_a_day() {
        let dir = std::env::temp_dir().join(format!("ls-tally-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("tool-errors.json");
        std::fs::write(&f, r#"{"v":1,"days":{"2026-03-12":{"read_file":1},"2026-03-13":{"read_file":0}}}"#).unwrap();
        let mut t = Tally::default();
        assert_eq!(t.add(f.clone(), "2026-03-14", "read_file"), None);
        assert_eq!(t.add(f.clone(), "2026-03-14", "read_file"), None);
        assert_eq!(t.add(f.clone(), "2026-03-14", "read_file").as_deref(), Some("read_file has failed 3 times today (usually 0.5 a day); it may have broken after an update"));
        assert_eq!(t.add(f.clone(), "2026-03-14", "read_file"), None, "once a day");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(saved["days"]["2026-03-14"]["read_file"], 4);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
