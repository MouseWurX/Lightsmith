//! Cycling targets to the one you name: press the game's cycle key, read the screen, stop when the name shows up as
//! newly targeted. The game's telemetry has no target fields and no target action, so the screen is the only source.
//!
//! A name counts when it matches what you said and wasn't on screen in that place before the press, so a ship's own
//! marker that was already showing doesn't stop the search. Its distance is read from the lines just under or beside
//! it, again at twice the size for the small numbers in the target box.
use super::screen::Line;
use super::speak;

/// Lowercase letters and digits, single spaces.
pub fn norm(s: &str) -> String {
    s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Whether a line of screen text names what you asked for: every word you said is in the line, allowing one wrong
/// letter in words of five letters or more (the reader's slips, such as 0 for O).
pub fn names(want: &str, line: &str) -> bool {
    let (want, line) = (norm(want), norm(line));
    if want.is_empty() { return false; }
    let words: Vec<&str> = line.split(' ').collect();
    want.split(' ').all(|w| words.iter().any(|l| *l == w || (w.len() >= 5 && edits(w, l) <= 1)))
}

/// A distance in a line ("(0.14KM)", "139.3m", "7.1 KM"), in meters. The reader's O for 0 is put right.
pub fn distance(text: &str) -> Option<f64> {
    let t: String = text.to_lowercase().chars().map(|c| if c == 'o' { '0' } else { c }).collect();
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' || b[i] == b',') { i += 1; }
            let num: f64 = t[start..i].replace(',', "").trim_end_matches('.').parse().ok()?;
            let mut j = i;
            while j < b.len() && b[j] == b' ' { j += 1; }
            let rest = &t[j..];
            if rest.starts_with("km") { return Some(num * 1000.0); }
            if rest.starts_with('m') && !rest.starts_with("m/") && !rest.starts_with("ms") { return Some(num); }
        } else {
            i += 1;
        }
    }
    None
}

/// A distance as said aloud: under a kilometer in meters, else kilometers to one decimal.
pub fn say_distance(m: f64) -> String {
    if m < 1000.0 { speak::quantity(m, "m") } else { format!("{} kilometers", speak::number(m / 1000.0)) }
}

/// The newly shown line naming what you asked for: in `after`, and not in `before` at about the same place.
pub fn find<'a>(want: &str, before: &[Line], after: &'a [Line]) -> Option<&'a Line> {
    after.iter().find(|l| {
        names(want, &l.text) && !before.iter().any(|b| norm(&b.text) == norm(&l.text) && (b.x - l.x).abs() < l.h.max(8.0) * 2.0 && (b.y - l.y).abs() < l.h.max(8.0) * 2.0)
    })
}

/// The area under and beside a name where its distance is: up to five lines down, a few name-widths across.
pub fn around(l: &Line) -> (f32, f32, f32, f32) {
    let h = l.h.max(8.0);
    (l.x - l.w, l.y - h, l.w * 3.0 + h * 4.0, h * 7.0)
}

/// The distance nearest under or beside the name, from `lines`.
pub fn distance_near(name: &Line, lines: &[Line]) -> Option<f64> {
    let (x, y, w, h) = around(name);
    lines.iter()
        .filter(|l| l.x + l.w >= x && l.x <= x + w && l.y + l.h >= y && l.y <= y + h)
        .filter_map(|l| distance(&l.text).map(|d| ((l.y - name.y).abs() + (l.x - name.x).abs() / 4.0, d)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, d)| d)
}

/// Which list the game cycles through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { Hostile, Friendly, Attacker }

impl Kind {
    pub fn word(self) -> &'static str {
        match self { Kind::Hostile => "hostile", Kind::Friendly => "friendly", Kind::Attacker => "attacker" }
    }
}

/// Presses per list before giving up.
pub const MAX_PRESSES: u32 = 12;

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: &str, x: f32, y: f32) -> Line { Line { text: t.into(), x, y, w: 120.0, h: 14.0 } }

    #[test]
    fn names_allow_the_readers_slips() {
        assert!(names("cutlass", "DRAKE CUTLASS BLACK"));
        assert!(names("Cutlass Black", "Drake Cut1ass Black"), "one wrong letter in a long word");
        assert!(!names("cutlass", "Drake Caterpillar"));
        assert!(!names("aurora", "Avenger Titan"));
        assert!(!names("", "anything"));
        assert!(names("Gladius", "AEGS GLADIUS"));
    }

    #[test]
    fn distances_read_as_meters() {
        assert_eq!(distance("(0.14KM)"), Some(140.0));
        assert_eq!(distance("139.3m"), Some(139.3));
        assert_eq!(distance("7.1 KM"), Some(7100.0));
        assert_eq!(distance("574.56M"), Some(574.56));
        assert_eq!(distance("VELOCITY OM/S"), None, "a speed is not a distance");
        assert_eq!(distance("(O.09KM)"), Some(90.0), "O read for 0");
        assert_eq!(say_distance(140.0), "one hundred forty meters");
        assert_eq!(say_distance(7100.0), "seven point one kilometers");
    }

    #[test]
    fn only_a_newly_shown_name_counts_and_its_distance_is_beside_it() {
        let before = vec![line("Drake Cutlass Black", 900.0, 400.0), line("ARGO MOLE", 1800.0, 1500.0)];
        let after = vec![line("Drake Cutlass Black", 902.0, 401.0), line("ARGO MOLE", 1800.0, 1500.0), line("DRAKE CUTLASS BLACK", 1700.0, 1480.0), line("(0.14KM)", 1710.0, 1500.0), line("2.5 KM", 300.0, 200.0)];
        let hit = find("cutlass", &before, &after).expect("the target box's name");
        assert_eq!(hit.x, 1700.0, "the marker already showing is skipped");
        assert_eq!(distance_near(hit, &after), Some(140.0));
        assert!(find("cutlass", &after, &after).is_none());
    }
}
