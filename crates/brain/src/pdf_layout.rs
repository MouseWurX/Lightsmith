//! A PDF as text the knowledge library can trust. A PDF holds letters and places, not words and equations: read
//! straight through, 10^-34 comes out as 10-34 and a fraction as two loose lines. So every piece is read with its place:
//!
//! - small raised or lowered text is written as a power or an index (10^{-34}, y_1);
//! - text in columns becomes table rows, with an empty cell where the page has one;
//! - a fraction is put back from its bar, and a root from the line over it, as LaTeX (\\frac{a}{b}, \\sqrt{x});
//! - what can't be told apart safely (sums with limits, matrices, sums set in columns, letters whose font doesn't say
//!   what they are) is replaced by `UNREADABLE`, so no fact is ever taken from half an equation. The words around it
//!   stay. The same mark stands where a small picture sits in a line of text; a larger one leaves `PICTURE`.

use crate::agent::doc_text::{Drawn, Run, LOST};

/// What stands where an equation was that a PDF doesn't give back.
pub const UNREADABLE: &str = "[equation not readable in this PDF]";

/// What stands where a page has a picture.
pub const PICTURE: &str = "[picture not read]";

/// A word of a line: where it is, how big, and whether it is part of an equation that can't be read.
#[derive(Debug, Clone)]
struct Item {
    x: f64,
    end: f64,
    text: String,
    /// 0 on the line, 1 raised, -1 lowered.
    level: i8,
    /// The same again for a power or index of its own on a raised or lowered piece.
    inner: i8,
    dead: bool,
    /// Whether a space stands before it.
    space: bool,
}

/// Where a marked equation is and what the PDF stores there, for a reader that looks at the page itself
/// (equation_reader.rs). Places are in the page's own points, as in `Drawn`.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    /// Counted from 0.
    pub page: usize,
    /// Left, bottom, right, top.
    pub area: (f64, f64, f64, f64),
    /// The size of its letters.
    pub size: f64,
    /// Its stored pieces in reading order: the text, and 1 raised, -1 lowered or 0 on its line. A letter nobody can
    /// name is `LOST`.
    pub stored: Vec<(String, i8)>,
    /// What stands in or right by the area without being part of the equation (left, bottom, right, top).
    pub others: Vec<(f64, f64, f64, f64)>,
}

/// Asked about each marked equation: what it says as LaTeX, or None to leave the mark.
pub type Ask<'a> = &'a mut dyn FnMut(&Spot) -> Option<String>;

#[derive(Debug, Clone)]
struct Line {
    y: f64,
    size: f64,
    items: Vec<Item>,
}

/// Letters drawn from Unicode's mathematical alphabets as plain ones, and the minus sign as people type it.
fn plain(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.chars().flat_map(|c| if ('\u{1d400}'..='\u{1d7ff}').contains(&c) { c.nfkc().collect::<Vec<_>>() } else if c == '\u{2212}' { vec!['-'] } else if c == '\u{a0}' { vec![' '] } else { vec![c] }).collect()
}

/// Whether a piece is prose (so never part of an equation): three letters in a row, or a short common word.
fn is_word(s: &str) -> bool {
    const SHORT: &[&str] = &["a", "an", "as", "at", "be", "by", "if", "in", "is", "it", "no", "of", "on", "or", "so", "to", "we", "do", "us", "I"];
    if s.contains('\\') {
        return false;
    }
    const MATHS: &[&str] = &["sin", "cos", "tan", "cot", "sec", "csc", "log", "exp", "lim", "max", "min", "sup", "inf", "det", "dim", "gcd", "sinh", "cosh", "tanh", "arg", "mod"];
    let t = s.trim_matches(|c: char| !c.is_alphanumeric());
    if SHORT.contains(&t) {
        return true;
    }
    let mut run = 0;
    let mut most = 0;
    for c in t.chars() {
        run = if c.is_alphabetic() && !('\u{370}'..='\u{3ff}').contains(&c) { run + 1 } else { 0 };
        most = most.max(run);
    }
    most >= 3 && !MATHS.contains(&t)
}

/// Marks that always need more than one line to read right, or that no font map explained.
fn is_built(c: char) -> bool {
    "\u{2211}\u{220f}\u{221a}\u{fffd}\u{2210}\u{22c3}\u{22c2}".contains(c) || ('\u{e000}'..='\u{f8ff}').contains(&c) || ('\u{239b}'..='\u{23b3}').contains(&c)
}

fn has_relation(l: &Line) -> bool {
    l.items.iter().any(|i| i.text.contains(['=', '<', '>', '\u{2264}', '\u{2265}', '\u{2248}', '\u{2261}', '\u{223c}']))
}

fn wordless(l: &Line) -> bool {
    !l.items.iter().any(|i| is_word(&i.text))
}

/// Brackets are drawn around the middle of what they hold, and the ringed letters of a list where they look right:
/// neither says where its line is.
fn floats(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().all(|c| "()[]{}|".contains(c) || ('\u{2460}'..='\u{24ff}').contains(&c))
}

/// Whether a line ends in a bracket closed around something tall: a power on it (or on a fraction) stands higher than one on a letter.
fn closed(items: &[Item]) -> bool {
    items.last().is_some_and(|i| i.text.ends_with([')', ']']) || (i.level == 0 && i.text.starts_with("\\frac"))) && items.iter().rev().take(12).any(|i| i.text.contains("\\frac") || i.text.contains("\\sqrt") || i.level > 0)
}

/// The page's pieces put on lines, small raised and lowered ones on the line they belong to. In a part of a fraction
/// (`small`) letters are already as small as they get, so a power there is as big as what it stands on.
fn lines(page: &Drawn, small: bool) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut end = 0f64;
    // The size of the last letters that stood on the line itself.
    let mut base = 0f64;
    // The raised or lowered piece being written: up or down, its height, its size, and whether it is only brackets yet.
    let mut script: Option<(i8, f64, f64, bool)> = None;
    // The brackets open on this line, and whether each stands on it or in a power.
    let mut open: Vec<(i8, i8)> = Vec::new();
    for (n, r) in page.runs.iter().enumerate() {
        let dy = |l: &Line| r.y - l.y;
        let (mut level, mut inner) = (0i8, 0i8);
        let mut dead = r.parts || r.text.chars().any(is_built);
        let mut same = false;
        if let Some(l) = out.last_mut() {
            let d = dy(l);
            let near = r.x > end - 1.2 * l.size && r.x < end + 40.0 * l.size;
            let beside = r.x > end - 1.2 * l.size && r.x < end + 0.9 * l.size;
            // An index can sit as little as a tenth of the letters' size below the line; small capitals sit on it.
            let lower = r.size < 0.87 * l.size || r.size < 0.87 * base;
            let index = beside && lower && d.abs() > 0.04 * l.size;
            let loose = floats(&r.text) && r.size > 0.75 * l.size && !(lower && d > 0.2 * l.size);
            // More of the power or index just before, or one on top of it.
            let on = script.filter(|s| r.x > end - 0.3 * s.2 && r.x < end + 0.6 * s.2 && r.size < 1.15 * s.2 && r.size < 1.02 * base.max(l.size));
            let off = on.map_or(0.0, |s| (r.y - s.1) / s.2);
            // A bracket's own height doesn't say where it stands. An opening one goes with what it opens on, a
            // closing one with the one it closes.
            let one = r.text.trim();
            let opens = matches!(one, "(" | "[" | "{").then(|| page.runs[n + 1..].iter().take(4).find(|q| !floats(&q.text))).flatten().filter(|q| q.x > r.x && q.x < r.x + r.w + 1.5 * r.size);
            let closes = matches!(one, ")" | "]" | "}") && !open.is_empty() && near;
            let fits = |y: f64, size: f64, q: &Run| (q.y - y).abs() < if q.text.starts_with("\\frac") { 0.3 } else { 0.13 } * size.max(q.size);
            if closes {
                same = true;
                (level, inner) = open.pop().expect("not empty");
            } else if opens.is_some_and(|q| fits(l.y, l.size, q) && near && d.abs() < 0.8 * l.size.max(r.size)) {
                same = true;
            } else if let Some(s) = opens.and_then(|q| on.filter(|s| fits(s.1, s.2, q) && d.abs() > 0.1 * l.size)) {
                same = true;
                level = s.0;
            } else if opens.is_some_and(|q| r.x > end + 0.9 * l.size || (q.size > 1.1 * l.size && !beside)) {
                // It opens something on a line of its own.
            } else if let Some(s) = on.filter(|s| (off.abs() < 0.12 || (off.abs() < 0.6 && (s.3 || floats(&r.text) || r.text.starts_with("\\frac")))) && d.abs() > 0.12 * l.size && s.2 < 1.15 * r.size) {
                same = true;
                level = s.0;
            } else if let Some(s) = on.filter(|s| off.abs() > 0.14 && off.abs() < 0.7 && (r.size < 0.87 * s.2 || ((d > 0.0) == (s.0 > 0) && d.abs() > 0.1 * l.size)) && !floats(&r.text)) {
                same = true;
                level = s.0;
                inner = if off > 0.0 { 1 } else { -1 };
            } else if beside && l.items.iter().all(|i| i.level == 0 && floats(&i.text)) && d.abs() < 0.6 * l.size.max(r.size) {
                // Only brackets so far: this is where the line is.
                same = true;
                l.y = r.y;
                l.size = r.size;
            } else if near && ((loose && d.abs() < 0.6 * l.size.max(r.size)) || (r.text.starts_with("\\frac") && d.abs() < 0.3 * l.size.max(r.size))) {
                same = true;
            } else if small && beside && !lower && r.x < end + 0.3 * l.size && d.abs() > 0.12 * l.size && d.abs() < if l.items.last().is_some_and(|i| i.text.ends_with([')', ']', '}'])) { 1.1 } else { 0.65 } * l.size {
                same = true;
                level = if d > 0.0 { 1 } else { -1 };
            } else if !index && d.abs() < 0.12 * l.size.max(r.size) && near {
                same = true;
                // Bigger letters on the line: they set its size, unless this is one large initial.
                if r.size > l.size * 1.15 && l.items.iter().all(|i| i.level == 0) && l.items.len() < 3 {
                    l.size = r.size;
                }
            } else if !index && d.abs() < 0.12 * l.size.max(r.size) {
                same = false;
            } else if (beside && lower && d.abs() < 0.75 * l.size.max(base)) || (beside && r.x < end + 0.5 * l.size && r.size < 1.02 * l.size.max(base) && d > 0.3 * l.size && d < 2.2 * l.size.max(base) && closed(&l.items)) {
                same = true;
                level = if d > 0.0 { 1 } else { -1 };
                // A power on a power: too deep to be sure of.
                if r.size < 0.58 * l.size {
                    dead = true;
                }
            } else if beside && !floats(&r.text) && l.size < 0.87 * r.size && d.abs() < 0.75 * r.size && l.items.len() <= 3 && !l.items.iter().any(|i| is_word(&i.text) || i.text.ends_with(['.', ':'])) {
                // The line began with a raised or lowered mark: what follows is the line itself.
                same = true;
                let was: i8 = if d < 0.0 { 1 } else { -1 };
                for i in &mut l.items {
                    i.level = was;
                }
                l.size = r.size;
                l.y = r.y;
            }
        }
        // An equals sign as large as the line's letters stands on the line, wherever the fraction before it left off.
        if level != 0 && base > 0.0 && r.size > 0.95 * base && matches!(r.text.trim(), "=" | "<" | ">" | "\u{2264}" | "\u{2265}" | "\u{2248}") {
            (level, inner) = (0, 0);
        }
        if !same {
            out.push(Line { y: r.y, size: r.size, items: Vec::new() });
            end = r.x;
            open.clear();
        }
        for c in r.text.chars() {
            match c {
                '(' | '[' | '{' => open.push((level, inner)),
                // One of its own was taken off above.
                ')' | ']' | '}' if r.text.trim().chars().count() > 1 => drop(open.pop()),
                _ => {}
            }
        }
        let l = out.last_mut().expect("just made");
        if level == 0 && !floats(&r.text) && !r.text.starts_with("\\frac") {
            base = r.size;
        }
        if level == 0 {
            script = None;
        } else if inner == 0 && script.is_none_or(|s| s.0 != level || s.3 || ((s.1 - r.y).abs() > 0.12 * s.2 && !floats(&r.text) && !r.text.starts_with("\\frac"))) {
            script = Some((level, r.y, r.size, floats(&r.text)));
        }
        // Small text above with small text right below it, further apart than a power and an index: a fraction whose bar
        // was not found.
        if level < 0 && r.y - l.y < -0.32 * base.max(l.size) {
            let over = |i: &Item| i.level > 0 && i.end > r.x + 0.3 * r.w && i.x < r.x + 0.7 * r.w;
            if l.items.iter().any(over) {
                dead = true;
                l.items.iter_mut().filter(|i| over(i)).for_each(|i| i.dead = true);
            }
        }
        let text = plain(&r.text);
        let n = text.chars().count().max(1) as f64;
        let step = r.w / n;
        let mut space = l.items.last().is_some_and(|p| r.x - p.end > 0.15 * l.size) || text.starts_with(char::is_whitespace);
        let mut at = 0f64;
        let whole = text.contains("\\frac{") || text.contains("\\sqrt") || text.contains("\\overline{") || text == PICTURE;
        for w in if whole { vec![&text[..]] } else { text.split_inclusive(char::is_whitespace).collect::<Vec<_>>() } {
            let len = w.chars().count() as f64;
            let t = w.trim();
            if !t.is_empty() {
                l.items.push(Item { x: r.x + at * step, end: r.x + (at + t.chars().count() as f64) * step, text: t.to_string(), level, inner, dead, space });
            }
            space = w.ends_with(char::is_whitespace) || (t.is_empty() && space);
            at += len;
        }
        // A trailing space belongs before the next piece.
        if text.ends_with(char::is_whitespace) {
            if let Some(p) = l.items.last_mut() {
                p.end = p.end.min(r.x + r.w - 0.2 * l.size);
            }
        }
        end = if same { end.max(r.x + r.w) } else { r.x + r.w };
    }
    out.retain(|l| !l.items.is_empty());
    out
}

/// A piece of an equation as it is put together: a run, and how far up and down it reaches.
#[derive(Debug, Clone)]
struct Piece {
    run: Run,
    low: f64,
    top: f64,
}

impl Piece {
    fn end(&self) -> f64 {
        self.run.x + self.run.w
    }
    fn mid(&self) -> f64 {
        self.run.x + self.run.w / 2.0
    }
}

/// Pieces written as one line, or None when they are more than that or hold something that can't be read.
fn one_line(pieces: &[Piece]) -> Option<String> {
    let mut runs: Vec<Run> = pieces.iter().map(|p| p.run.clone()).collect();
    runs.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut ls = lines(&Drawn { runs, ..Default::default() }, true);
    if ls.len() != 1 || ls[0].items.iter().any(|i| i.dead) {
        return None;
    }
    let t = write(&ls.remove(0).items);
    (!t.is_empty()).then_some(t)
}

/// Puts back what is built around a level line: fractions (text centred right above and right below a bar as long as
/// the longer of the two) and roots (a root sign with a line over what follows it). The innermost go first, so each can
/// be part of the next. Anything that only looks like one is left for `find_built` to mark.
fn build(page: &Drawn) -> Drawn {
    let plain_piece = |r: &Run| Piece { low: r.y - 0.22 * r.size, top: r.y + 0.7 * r.size, run: r.clone() };
    let ps: Vec<Option<Piece>> = flattened(&page.runs).iter().map(|r| Some(plain_piece(r))).collect();
    let mut ps = unglued(ps);
    accents(&mut ps);
    // A line drawn right under words is an underline (a link, a heading), never a fraction's bar.
    let under = |&(a, z, y): &(f64, f64, f64)| page.runs.iter().any(|r| r.x < z && r.x + r.w > a && r.y - y > 0.0 && r.y - y < 0.17 * r.size && r.text.chars().filter(|c| c.is_alphabetic()).count() >= 2);
    let mut lined: Vec<bool> = page.rules.iter().map(under).collect();
    // Drawn word by word, the part under a number ("4.3 Multiply") goes with the part under the words next to it.
    for k in (0..lined.len()).chain((0..lined.len()).rev()) {
        let r = page.rules[k];
        lined[k] = lined[k] || page.rules.iter().zip(&lined).any(|(q, on)| *on && (q.2 - r.2).abs() < 0.3 && q.0 - r.1 < 5.0 && r.0 - q.1 < 5.0);
    }
    let level: Vec<(f64, f64, f64)> = page.rules.iter().zip(&lined).filter(|(_, on)| !**on).map(|(r, _)| *r).collect();
    let mut rules: Vec<(f64, f64, f64)> = level.iter().copied().filter(|r| r.1 - r.0 < 400.0).collect();
    rules.sort_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
    let mut kept: Vec<(f64, f64, f64)> = level.iter().copied().filter(|r| r.1 - r.0 >= 400.0).collect();
    // Some books set their bars as letters: a row of underscores under a numerator, a long dash after a root sign. They
    // are taken out while the bars are tried, and what was no bar (a blank to fill in) goes back.
    let mut typed: Vec<(Vec<(usize, Piece)>, (f64, f64, f64))> = Vec::new();
    for k in 0..ps.len() {
        let Some(p) = &ps[k] else { continue };
        let t = p.run.text.trim();
        let y = if t.is_empty() {
            continue;
        } else if t.chars().all(|c| c == '_') {
            p.run.y - 0.12 * p.run.size
        } else if t.chars().all(|c| c == '\u{2014}' || c == ' ') && ps.iter().flatten().any(|q| is_root(&q.run.text) && (q.end() - p.run.x).abs() < 0.35 * q.run.size + 1.0 && (q.run.y - p.run.y).abs() < 2.0 * q.run.size) {
            p.run.y + 0.25 * p.run.size
        } else {
            continue;
        };
        let bar = (p.run.x, p.end(), y);
        // Set in pieces that touch: one bar.
        let more = typed.iter().rposition(|l| (l.1.2 - y).abs() < 0.5 && (l.1.1 - bar.0).abs() < 0.3 * p.run.size);
        match more {
            Some(n) => {
                typed[n].1.1 = bar.1;
                typed[n].0.push((k, p.clone()));
            }
            None => typed.push((vec![(k, p.clone())], bar)),
        }
        ps[k] = None;
    }
    rules.extend(typed.iter().map(|t| t.1));
    rules.sort_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
    // The same bar drawn twice, or in two parts.
    let same = |r: &(f64, f64, f64), q: &(f64, f64, f64)| (r.0 - q.0).abs() < 0.5 && (r.1 - q.1).abs() < 0.5 && (r.2 - q.2).abs() < 0.5;
    let mut bars: Vec<(f64, f64, f64)> = Vec::new();
    for r in rules {
        if !bars.iter().any(|q| same(&r, q)) {
            bars.push(r);
        }
    }
    // What one bar takes up can make the next one plain (a fraction under a fraction), so those left get another turn.
    for _ in 0..4 {
        let before = bars.len();
        for r in bars.clone() {
            if root(&mut ps, &bars, r.0, r.1, r.2) || fraction(&mut ps, &bars, r.0, r.1, r.2) {
                bars.retain(|q| *q != r);
            }
        }
        if bars.len() == before {
            break;
        }
    }
    bars.retain(|b| !overline(&mut ps, *b));
    for (pieces, bar) in typed {
        if let Some(n) = bars.iter().position(|b| *b == bar) {
            bars.remove(n);
            pieces.into_iter().for_each(|(k, p)| ps[k] = Some(p));
        }
    }
    kept.extend(bars);
    // Pictures go back to where they were drawn, unless the page writes over them.
    let mut runs: Vec<Run> = Vec::new();
    let mut pictures = page.pictures.iter().peekable();
    for (n, p) in ps.iter().enumerate() {
        while let Some(q) = pictures.next_if(|q| q.0 <= n) {
            runs.extend(picture(page, q));
        }
        runs.extend(p.as_ref().map(|p| p.run.clone()));
    }
    runs.extend(pictures.filter_map(|q| picture(page, q)));
    Drawn { runs, rules: kept, pictures: Vec::new() }
}

/// Some PDFs were made by a program that set powers, indexes and fractions as small digits on the line itself: "x3" for
/// a cube, "92" for nine halves. What they were can't be told, so they are marked as lost, never read as plain numbers.
fn flattened(runs: &[Run]) -> Vec<Run> {
    let mut out = runs.to_vec();
    for k in 0..runs.len() {
        let r = &runs[k];
        let t = r.text.trim();
        let digits = !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
        let letter = t.len() == 1 && t.chars().all(|c| c.is_ascii_lowercase());
        if !digits && !letter {
            continue;
        }
        let bigger = |q: &Run| r.size < 0.8 * q.size && (r.y - q.y).abs() < 0.01 * q.size && !floats(&q.text);
        let before = k.checked_sub(1).map(|j| &runs[j]).filter(|q| bigger(q) && (r.x - q.x - q.w).abs() < 0.08 * q.size);
        let after = runs.get(k + 1).filter(|q| bigger(q) && (q.x - r.x - r.w).abs() < 0.08 * q.size);
        let last = before.and_then(|q| q.text.chars().last());
        let one = before.is_some_and(|q| q.text.trim().chars().count() == 1);
        if (digits && (last.is_some_and(|c| c.is_alphanumeric() || c == ')') || after.is_some_and(|q| q.text.starts_with(char::is_alphanumeric)))) || (letter && one && last.is_some_and(char::is_alphabetic)) {
            out[k].text = LOST.to_string();
        }
    }
    out
}

/// What a picture leaves in the text: a lost letter in a line of text, a mark of its own when it is larger, nothing
/// when words are drawn over it (a background, a coloured box).
fn picture(page: &Drawn, &(_, x, y, w, h): &(usize, f64, f64, f64, f64)) -> Option<Run> {
    if page.runs.iter().any(|r| r.x + 0.5 * r.w > x && r.x + 0.5 * r.w < x + w && r.y > y - 0.5 && r.y + 0.4 * r.size < y + h) {
        return None;
    }
    if h < 45.0 {
        // On the line of the text next to it, if there is any.
        let beside = page.runs.iter().filter(|r| r.y > y - 1.0 && r.y < y + h && (r.x > x - 90.0 && r.x < x + w + 90.0)).min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()));
        let (at, size) = beside.map_or((y, h.min(12.0)), |r| (r.y, r.size));
        return Some(Run { x, y: at, w, size, text: LOST.to_string(), parts: true });
    }
    Some(Run { x, y: y + h / 2.0, w, size: 10.0, text: PICTURE.into(), parts: false })
}

/// Whether another bar, at least `wide` long, lies between a piece and the bar at `y`: then it belongs to that one.
fn parted(p: &Piece, bars: &[(f64, f64, f64)], y: f64, wide: f64) -> bool {
    let part = 0.3 * p.run.size;
    let between = |b: f64| if p.low + p.top > 2.0 * y { b > y + 1.0 && b < p.low + part } else { b < y - 1.0 && b > p.top - part };
    bars.iter().any(|b| b.0 < p.mid() && b.1 > p.mid() && b.1 - b.0 >= wide && between(b.2))
}

/// An accent set in one piece with what stands before it ("+ \u{2d9}" and then the "x" it belongs to) becomes a piece of its own.
fn unglued(ps: Vec<Option<Piece>>) -> Vec<Option<Piece>> {
    let mut out = Vec::with_capacity(ps.len());
    for k in 0..ps.len() {
        let Some(p) = &ps[k] else { continue };
        let t = p.run.text.trim_end();
        let next = ps.get(k + 1).and_then(|q| q.as_ref());
        let cut = t.char_indices().next_back().filter(|(at, c)| *at > 0 && "\u{2d9}\u{20d7}\u{2dc}\u{2c6}\u{af}\u{2c9}\u{2c7}\u{a8}".contains(*c));
        match (cut, next) {
            // The accent reaches over the next piece, which starts to the left of where this one ends.
            (Some((at, c)), Some(q)) if q.run.x < p.end() - 0.1 * p.run.size && (q.run.y - p.run.y).abs() < 0.3 * p.run.size => {
                let w = (p.end() - q.run.x - 0.1 * p.run.size).clamp(0.1 * p.run.size, 0.5 * p.run.size);
                let (mut rest, mut mark) = (p.clone(), p.clone());
                rest.run.text = t[..at].to_string();
                rest.run.w = p.run.w - w;
                mark.run.text = c.to_string();
                mark.run.x = p.end() - w;
                mark.run.w = w;
                out.extend([Some(rest), Some(mark)]);
            }
            _ => out.push(Some(p.clone())),
        }
    }
    out
}

/// Accents are drawn as a letter of their own over the next one: put together, as LaTeX over a letter of maths
/// (\\vec{v}, \\hat{x}) and as one letter in a word.
fn accents(ps: &mut [Option<Piece>]) {
    const KINDS: &[(&str, char, &str)] = &[
        ("\u{20d7}\u{2192}", '\u{20d7}', "vec"),
        ("\u{303}~\u{2dc}", '\u{303}', "tilde"),
        ("\u{302}^\u{2c6}", '\u{302}', "hat"),
        ("\u{304}\u{af}\u{2c9}", '\u{304}', "bar"),
        ("\u{307}\u{2d9}", '\u{307}', "dot"),
        ("\u{308}\u{a8}", '\u{308}', "ddot"),
        ("\u{30c}\u{2c7}", '\u{30c}', "check"),
        ("\u{306}\u{2d8}", '\u{306}', "breve"),
        ("\u{301}\u{b4}", '\u{301}', "acute"),
        ("\u{300}`", '\u{300}', "grave"),
        ("\u{30a}\u{2da}", '\u{30a}', "mathring"),
        ("\u{30b}\u{2dd}", '\u{30b}', "H"),
    ];
    for k in 0..ps.len() {
        let Some(m) = &ps[k] else { continue };
        let mut c = m.run.text.trim().chars();
        let (Some(sign), None) = (c.next(), c.next()) else { continue };
        let Some(&(_, mark, name)) = KINDS.iter().find(|n| n.0.contains(sign)) else { continue };
        // The letter under it: drawn next (or just before), so far left that the two overlap.
        let mark_at = m.run.clone();
        let under = |k: usize| {
            ps.get(k).and_then(|p| p.as_ref()).is_some_and(|p| {
                let one = p.run.w / p.run.text.trim().chars().count().max(1) as f64;
                let (d, size) = (mark_at.y - p.run.y, p.run.size);
                let middle = mark_at.x + 0.5 * mark_at.w;
                d > -0.1 * size && d < 0.65 * size && middle > p.run.x - 0.1 * size && middle < p.run.x + one + 0.25 * size && p.run.x < mark_at.x + mark_at.w - 0.1 * size && p.run.text.trim_start().starts_with(char::is_alphanumeric)
            })
        };
        let Some(j) = [k + 1, k + 2, k.wrapping_sub(1)].into_iter().find(|j| under(*j)) else { continue };
        let joins = k > 0 && ps[k - 1].as_ref().is_some_and(|p| p.run.text.ends_with(char::is_alphabetic) && (p.run.y - ps[j].as_ref().map_or(0.0, |q| q.run.y)).abs() < 0.5 && (p.end() - mark_at.x).abs() < 0.12 * p.run.size && p.run.text.trim().chars().count() > 1);
        let Some(p) = ps[j].as_mut() else { continue };
        let t = p.run.text.trim_start().to_string();
        let first = t.chars().next().expect("not empty");
        let rest = &t[first.len_utf8()..];
        let in_word = joins || (rest.chars().take_while(|c| c.is_alphabetic()).count() >= 2);
        p.run.text = if in_word {
            use unicode_normalization::UnicodeNormalization;
            [first, mark].into_iter().nfc().collect::<String>() + rest
        } else {
            format!("\\{name}{{{}}}{rest}", plain(&first.to_string()))
        };
        ps[k] = None;
    }
}

/// A line right over letters, as long as they are: a repeating decimal, a mean, a complement, a segment.
fn overline(ps: &mut [Option<Piece>], (a, z, y): (f64, f64, f64)) -> bool {
    let over = |p: &Piece| { let h = (y - p.run.y) / p.run.size; h > 0.55 && h < 1.2 };
    let v: Vec<usize> = (0..ps.len()).filter(|k| ps[*k].as_ref().is_some_and(|p| over(p) && p.end() > a + 0.5 && p.run.x < z - 0.5)).collect();
    let Some(&first) = v.first() else { return false };
    let size = v.iter().filter_map(|k| ps[*k].as_ref()).map(|p| p.run.size).fold(0.0, f64::max);
    if z - a > 12.0 * size || z - a < 0.25 * size {
        return false;
    }
    // The end of a number: only the digits under the line.
    if let (1, Some(p)) = (v.len(), ps[first].as_mut()) {
        let t = p.run.text.trim_end().to_string();
        let n = ((z - a) / (0.5 * p.run.size)).round() as usize;
        let digits = t.chars().rev().take_while(char::is_ascii_digit).count();
        if n > 0 && n <= digits && a > p.run.x + 0.3 * p.run.size && (p.end() - z).abs() < 0.25 * size {
            let at = t.len() - n;
            p.run.text = format!("{}\\overline{{{}}}", &t[..at], &t[at..]);
            return true;
        }
    }
    let mut inner: Vec<Piece> = v.iter().filter_map(|k| ps[*k].clone()).collect();
    let after = past_end(&mut inner, z);
    let (x0, x1) = (inner.iter().map(|p| p.run.x).fold(f64::MAX, f64::min), inner.iter().map(Piece::end).fold(f64::MIN, f64::max));
    if (x0 - a).abs() > 0.3 * size || (x1 - z).abs() > 0.3 * size || inner.iter().any(|p| is_word(&p.run.text)) {
        return false;
    }
    let Some(t) = one_line(&inner).filter(|t| t.contains(char::is_alphanumeric) && !t.contains('\u{2013}') && even(t)) else { return false };
    let line = inner.iter().map(|p| p.run.y).fold(f64::MAX, f64::min);
    let (low, top) = (inner.iter().map(|p| p.low).fold(f64::MAX, f64::min), y);
    v.iter().for_each(|k| ps[*k] = None);
    ps[first] = Some(Piece { run: Run { x: a, y: line, w: z - a, size, text: format!("\\overline{{{t}}}{after}"), parts: false }, low, top });
    true
}

fn is_root(t: &str) -> bool {
    t.trim_end().ends_with('\u{221a}')
}

/// A root: its sign ends where the line over what it covers begins.
/// Whether every bracket that opens in here also closes in here.
fn even(t: &str) -> bool {
    let mut open = 0;
    t.chars().all(|c| {
        open += match c {
            '(' | '[' => 1,
            ')' | ']' => -1,
            _ => 0,
        };
        open >= 0
    }) && open == 0
}

/// A comma or full stop set in one piece with letters that a line covers, but past the end of that line: it is not
/// under it. Taken off here, and written after.
fn past_end(inner: &mut [Piece], z: f64) -> String {
    let Some(p) = inner.iter_mut().max_by(|a, b| a.end().total_cmp(&b.end())) else { return String::new() };
    let t = p.run.text.trim_end().to_string();
    let kept = t.trim_end_matches([',', '.', ';', ':']);
    if kept.is_empty() || kept.len() == t.len() || p.end() < z + 0.1 * p.run.size {
        return String::new();
    }
    p.run.w = z - p.run.x;
    p.run.text = kept.to_string();
    t[kept.len()..].to_string()
}

fn root(ps: &mut [Option<Piece>], bars: &[(f64, f64, f64)], a: f64, z: f64, y: f64) -> bool {
    // The nearest sign under this line: the row below may have one at the same place. Some fonts hang the sign from its
    // top (the line is at its own height), others stand it on the line of text (the line is over it); a line across its
    // middle is a fraction's bar.
    let over = |p: &Piece| { let h = (y - p.run.y) / p.run.size; (h > -0.12 && h < 0.2) || (h > 0.7 && h < 3.5) };
    let sign = (0..ps.len())
        .filter(|k| ps[*k].as_ref().is_some_and(|p| is_root(&p.run.text) && (p.end() - a).abs() < 0.35 * p.run.size + 1.0 && over(p)))
        .min_by(|j, k| { let up = |k: &usize| ps[*k].as_ref().map_or(f64::MAX, |p| y - p.run.y); up(j).total_cmp(&up(k)) });
    let Some(s) = sign else { return false };
    let size = ps[s].as_ref().expect("just found").run.size;
    let held = |k: usize| ps[k].as_ref().filter(|p| k != s && p.mid() > a && p.mid() < z && p.top < y + 0.35 * size && p.low > y - 3.5 * size && !parted(p, bars, y, z - a - 1.0));
    // What is right under the line, then all that stands on the same line as that.
    let first = (0..ps.len()).filter_map(|k| held(k).map(|p| (k, p.top))).max_by(|j, k| j.1.total_cmp(&k.1)).filter(|t| y - t.1 < 0.8 * size);
    let mut under: Vec<usize> = first.into_iter().map(|t| t.0).collect();
    let foot = loop {
        let reach = under.iter().filter_map(|k| ps[*k].as_ref()).fold((f64::MAX, f64::MIN), |r, p| (r.0.min(p.low), r.1.max(p.top)));
        let more: Vec<usize> = (0..ps.len()).filter(|k| !under.contains(k) && held(*k).is_some_and(|p| p.low < reach.1 - 0.3 * p.run.size && p.top > reach.0 + 0.3 * p.run.size)).collect();
        if more.is_empty() {
            break reach.0;
        }
        under.extend(more);
    };
    under.sort_unstable();
    // Nothing under the line, or another row right below: more than this can put back.
    if under.is_empty() || (0..ps.len()).any(|k| !under.contains(&k) && held(k).is_some_and(|p| foot - p.top < 0.2 * p.run.size)) {
        return false;
    }
    // A sign that stands on the line of text stands where what it covers does.
    let stands = ps[s].as_ref().map_or(0.0, |p| p.run.y);
    if y - stands > 0.5 * size && foot - stands > 0.9 * size {
        return false;
    }
    let mut inner: Vec<Piece> = under.iter().filter_map(|k| ps[*k].clone()).collect();
    let after = past_end(&mut inner, z);
    let big = inner.iter().map(|p| p.run.size).fold(0.0, f64::max);
    let Some(t) = one_line(&inner) else { return false };
    let line = inner.iter().filter(|p| p.run.size > 0.9 * big).map(|p| p.run.y).fold(f64::MAX, f64::min);
    let (low, top) = (inner.iter().map(|p| p.low).fold(f64::MAX, f64::min), y);
    // A small number tucked over the sign is the root's degree.
    let x0 = ps[s].as_ref().expect("the sign").run.x;
    let degree = (0..ps.len()).find(|k| *k != s && !under.contains(k) && ps[*k].as_ref().is_some_and(|p| p.run.size < 0.87 * big && p.end() > x0 + 0.25 * big && p.end() < a + 0.1 * big && p.run.x > x0 - 0.9 * big && p.run.y > line + 0.15 * big && p.run.y < y && p.run.text.trim().chars().all(char::is_alphanumeric)));
    let d = degree.and_then(|k| ps[k].take()).map(|p| (p.run.x, p.run.text.trim().to_string()));
    let sign = ps[s].take().expect("the sign");
    let before = sign.run.text.trim_end().trim_end_matches('\u{221a}').to_string();
    let x = d.as_ref().map_or(sign.run.x, |d| d.0.min(sign.run.x));
    let at = under.iter().copied().chain([s]).min().unwrap_or(s);
    under.iter().for_each(|k| ps[*k] = None);
    let text = format!("{before}\\sqrt{}{{{t}}}{after}", d.map_or(String::new(), |d| format!("[{}]", d.1)));
    ps[at] = Some(Piece { run: Run { x, y: line, w: z - x, size: big, text, parts: false }, low, top });
    true
}

fn fraction(ps: &mut [Option<Piece>], bars: &[(f64, f64, f64)], a: f64, z: f64, y: f64) -> bool {
    let near = |up: bool| -> Vec<usize> {
        let gap = |p: &Piece| if up { p.low - y } else { y - p.top };
        // What is closest to the bar first.
        let mut v: Vec<usize> = (0..ps.len())
            .filter(|k| ps[*k].as_ref().is_some_and(|p| p.end() > a + 0.3 && p.run.x < z - 0.3 && gap(p) > -0.35 * p.run.size && gap(p) < 0.75 * p.run.size && !parted(p, bars, y, 0.0)))
            .min_by(|j, k| { let g = |k: &usize| ps[*k].as_ref().map_or(f64::MAX, gap); g(j).total_cmp(&g(k)) })
            .into_iter()
            .collect();
        // Then all that stands on the same line as that: the rest of it, brackets, powers.
        for _ in 0..8 {
            let reach = v.iter().filter_map(|k| ps[*k].as_ref()).fold((f64::MAX, f64::MIN), |r, p| (r.0.min(p.low), r.1.max(p.top)));
            let more: Vec<usize> = (0..ps.len())
                .filter(|k| !v.contains(k))
                .filter(|k| {
                    ps[*k].as_ref().is_some_and(|p| {
                        let part = 0.3 * p.run.size;
                        p.end() > a + 0.3 && p.run.x < z - 0.3 && p.low < reach.1 - part && p.top > reach.0 + part && (if up { p.run.y > y } else { p.run.y < y }) && !parted(p, bars, y, 0.0)
                    })
                })
                .collect();
            if more.is_empty() {
                break;
            }
            v.extend(more);
        }
        v
    };
    let (up, down) = (near(true), near(false));
    // A line over a list's bullet belongs to the words above it.
    let bullet = |v: &[usize]| v.iter().filter_map(|k| ps[*k].as_ref()).all(|p| p.run.text.trim().chars().all(|c| "\u{2022}\u{25e6}\u{25aa}\u{25cf}".contains(c)));
    if up.is_empty() || down.is_empty() || bullet(&down) || up.iter().any(|k| down.contains(k)) {
        return false;
    }
    let of = |v: &[usize]| -> Vec<Piece> { v.iter().filter_map(|k| ps[*k].clone()).collect() };
    let (top, low) = (of(&up), of(&down));
    let ends = |v: &[Piece]| (v.iter().map(|p| p.run.x).fold(f64::MAX, f64::min), v.iter().map(Piece::end).fold(f64::MIN, f64::max));
    let size = top.iter().chain(&low).map(|p| p.run.size).fold(0.0, f64::max);
    let slack = 0.3 * size;
    let (t, l) = (ends(&top), ends(&low));
    // Both inside the bar and in its middle, the longer one nearly as long as it: a table's line or an underline isn't.
    let set = |e: (f64, f64)| e.0 > a - slack && e.1 < z + slack && ((e.0 - a) - (z - e.1)).abs() < 0.7 * size;
    if !set(t) || !set(l) || (z - a) - (t.1 - t.0).max(l.1 - l.0) > 1.1 * size {
        return false;
    }
    // Numbers in a column with a line under them are a sum, not a fraction: another row sits right on top, or a sign
    // stands before the last row, and nothing goes on beside the line.
    let head = top.iter().map(|p| p.top).fold(f64::MIN, f64::max);
    let foot = low.iter().map(|p| p.low).fold(f64::MAX, f64::min);
    // A shorter bar right on top of it or right below: one of the two is a fraction itself, and that goes first.
    if bars.iter().any(|b| b.1 - b.0 < z - a + 0.5 && b.0 > a - 1.0 && b.1 < z + 1.0 && ((b.2 > head - 0.2 * size && b.2 < head + 0.45 * size) || (b.2 < foot + 0.2 * size && b.2 > foot - 0.45 * size))) {
        return false;
    }
    // Wide gaps at the same places above and below the bar: the head row of a table and the row under it.
    let gaps = |v: &[Piece]| -> Vec<f64> {
        let mut v: Vec<&Piece> = v.iter().collect();
        v.sort_by(|p, q| p.run.x.total_cmp(&q.run.x));
        v.windows(2).filter(|w| w[1].run.x - w[0].end() > 0.7 * size).map(|w| (w[1].run.x + w[0].end()) / 2.0).collect()
    };
    let digits = |p: &Piece| p.run.text.chars().any(|c| c.is_ascii_digit()) && p.run.text.chars().all(|c| c.is_ascii_digit() || " .,+-\u{2212}\u{d7}$%".contains(c));
    // The bar sits a quarter of a letter above the line the fraction is on: that of the text beside it, if any.
    let beside = ps
        .iter()
        .enumerate()
        .filter(|(k, _)| !up.contains(k) && !down.contains(k))
        .filter_map(|(_, p)| p.as_ref())
        .filter(|p| !floats(&p.run.text))
        .filter(|p| ((p.run.y + 0.25 * p.run.size) - y).abs() < 0.13 * p.run.size && ((p.end() <= a + 1.0 && a - p.end() < 1.5 * p.run.size) || (p.run.x >= z - 1.0 && p.run.x - z < 1.5 * p.run.size)))
        .max_by(|p, q| p.run.size.total_cmp(&q.run.size));
    let flanked = ps.iter().enumerate().any(|(k, p)| !up.contains(&k) && !down.contains(&k) && p.as_ref().is_some_and(|p| ((p.end() <= a + 1.0 && a - p.end() < 0.6 * size) || (p.run.x >= z - 1.0 && p.run.x - z < 0.6 * size)) && if floats(&p.run.text) { p.low < head && p.top > foot } else { p.low < y && p.top > y }));
    let (over, under) = (gaps(&top), gaps(&low));
    // Rows of a truth table, or a rule of inference: a line between them is not a division.
    let truth = low.len() > 1 && low.iter().all(|p| p.run.text.split_whitespace().all(|t| t == "T" || t == "F"));
    let rule = top.iter().chain(&low).any(|p| p.run.text.contains(['\u{21d2}', '\u{21d4}', '\u{22a2}', '\u{22a5}']));
    if truth || rule {
        return false;
    }
    let shared = over.iter().filter(|g| under.iter().any(|h| (*g - h).abs() < 0.8 * size)).count();
    if shared > 2 || (shared > 0 && beside.is_none() && !flanked) {
        return false;
    }
    let column = beside.is_none() && !flanked && top.iter().all(digits) && (top.iter().any(|p| p.run.text.trim_start().starts_with(['+', '\u{d7}'])) || ps.iter().enumerate().any(|(k, p)| !up.contains(&k) && p.as_ref().is_some_and(|p| digits(p) && !parted(p, bars, y, 0.0) && p.end() > a && p.run.x < z && p.low - head > -0.4 * size && p.low - head < 0.75 * size)));
    if column {
        return false;
    }
    let (Some(n), Some(d)) = (one_line(&top), one_line(&low)) else { return false };
    let (line, big) = beside.map_or((y - 0.25 * size, size), |p| (p.run.y, p.run.size));
    let at = up.iter().chain(&down).copied().min().expect("not empty");
    up.iter().chain(&down).for_each(|k| ps[*k] = None);
    ps[at] = Some(Piece { run: Run { x: a, y: line, w: z - a, size: big, text: format!("\\frac{{{n}}}{{{d}}}"), parts: false }, low: foot, top: head });
    true
}

/// Marks every piece that belongs to an equation built over several lines.
fn find_built(ls: &mut [Line], page: &Drawn) {
    // Fraction bars: text right above and right below, all of it inside the bar's ends, and the rest of the equation
    // beside it. A table's lines have nothing beside them.
    for &(a, z, y) in page.rules.iter().filter(|r| r.1 - r.0 < 300.0) {
        let over = |i: &Item| i.end > a && i.x < z;
        let inside = |i: &Item| i.x > a - 2.5 && i.end < z + 2.5;
        let pick = |up: bool| -> Vec<(usize, usize)> {
            let mut v = Vec::new();
            for (n, l) in ls.iter().enumerate() {
                let d = l.y - y;
                if (up && d > -0.05 * l.size && d < 0.95 * l.size) || (!up && d < -0.3 * l.size && d > -1.15 * l.size) {
                    v.extend(l.items.iter().enumerate().filter(|(_, i)| over(i)).map(|(k, _)| (n, k)));
                }
            }
            v
        };
        let (top, low) = (pick(true), pick(false));
        if top.is_empty() || low.is_empty() || !top.iter().chain(&low).all(|(n, k)| inside(&ls[*n].items[*k])) {
            continue;
        }
        let beside = ls.iter().any(|l| (l.y - (y - 0.25 * l.size)).abs() < 0.2 * l.size && l.items.iter().any(|i| (i.end <= a + 1.0 && a - i.end < 2.0 * l.size) || (i.x >= z - 1.0 && i.x - z < 2.0 * l.size)));
        let small = z - a < 60.0;
        if beside || small {
            for (n, k) in top.into_iter().chain(low) {
                ls[n].items[k].dead = true;
            }
            // The line the bar sits on: what touches the bar on either side is part of the same equation.
            for l in ls.iter_mut().filter(|l| (l.y - (y - 0.25 * l.size)).abs() < 0.2 * l.size) {
                for i in l.items.iter_mut().filter(|i| !is_word(&i.text) && i.end > a - 1.2 * l.size && i.x < z + 1.2 * l.size) {
                    i.dead = true;
                }
            }
        }
    }
    // Rows set closer than lines of text are, or a row of loose terms right by an equation: a matrix, cases, limits.
    for n in 1..ls.len() {
        let (p, l) = (&ls[n - 1], &ls[n]);
        let gap = (p.y - l.y).abs() / p.size.max(l.size);
        let x = |l: &Line| (l.items.iter().map(|i| i.x).fold(f64::MAX, f64::min), l.items.iter().map(|i| i.end).fold(f64::MIN, f64::max));
        let ((a, b), (c, d)) = (x(p), x(l));
        let s = 2.0 * p.size.max(l.size);
        let close = a < d + s && c < b + s;
        let loose = |l: &Line| wordless(l) && !has_relation(l);
        let stacked = (gap < 0.85 && (wordless(p) || wordless(l))) || (gap < 1.4 && ((loose(p) && has_relation(l) && wordless(l)) || (loose(l) && has_relation(p) && wordless(p))));
        if close && gap > 0.12 && stacked {
            for l in &mut ls[n - 1..=n] {
                if wordless(l) {
                    l.items.iter_mut().for_each(|i| i.dead = true);
                }
            }
        }
    }
    // What is part of one spreads: along its line up to the next word, and to loose rows and small marks near it.
    for _ in 0..6 {
        let mut changed = false;
        for l in ls.iter_mut() {
            let size = l.size;
            for k in 0..l.items.len() {
                if !l.items[k].dead {
                    continue;
                }
                for j in [k.checked_sub(1), Some(k + 1)].into_iter().flatten() {
                    if j >= l.items.len() {
                        continue;
                    }
                    let (a, b) = (&l.items[k.min(j)], &l.items[k.max(j)]);
                    if !l.items[j].dead && !is_word(&l.items[j].text) && b.x - a.end < 2.5 * size {
                        l.items[j].dead = true;
                        changed = true;
                    }
                }
            }
        }
        for n in 0..ls.len() {
            if ls[n].items.iter().all(|i| i.dead) || !wordless(&ls[n]) || ls[n].items.len() > 14 {
                continue;
            }
            let me = &ls[n];
            let (a, z) = (me.items.iter().map(|i| i.x).fold(f64::MAX, f64::min), me.items.iter().map(|i| i.end).fold(f64::MIN, f64::max));
            let by = ls.iter().enumerate().any(|(m, l)| {
                let s = l.size.max(me.size);
                m != n && m.abs_diff(n) <= 6 && (l.y - me.y).abs() < 1.6 * s && (me.size < 0.87 * l.size || !has_relation(me)) && l.items.iter().any(|i| i.dead && i.x < z + 2.0 * s && i.end > a - 2.0 * s)
            });
            if by {
                ls[n].items.iter_mut().for_each(|i| i.dead = true);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Asks `ask` about each marked equation of a page, and puts what it says where the mark would stand.
fn ask_spots(ls: &mut Vec<Line>, page: usize, ask: Ask) {
    type Area = (f64, f64, f64, f64);
    let area = |l: &Line, i: &Item| -> Area { (i.x, l.y - 0.35 * l.size, i.end, l.y + 0.95 * l.size) };
    let both = |p: Area, q: Area| (p.0.min(q.0), p.1.min(q.1), p.2.max(q.2), p.3.max(q.3));
    let pieces = |t: &str| !t.chars().any(char::is_alphanumeric) && t.chars().any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || ('\u{239b}'..='\u{23b3}').contains(&c));
    // One equation: its area, the size of its letters, its items (line, place), and whether it is only parts of brackets.
    struct Group {
        area: Area,
        size: f64,
        items: Vec<(usize, usize)>,
        brackets: bool,
    }
    let mut groups: Vec<Group> = Vec::new();
    for (n, l) in ls.iter().enumerate() {
        let mut last: Option<usize> = None;
        for (k, i) in l.items.iter().enumerate().filter(|(_, i)| i.dead) {
            match last {
                Some(p) if p + 1 == k && i.x - l.items[p].end < 2.5 * l.size => {
                    let g = groups.last_mut().expect("one before");
                    g.area = both(g.area, area(l, i));
                    g.items.push((n, k));
                    g.brackets = g.brackets && pieces(&i.text);
                }
                _ => groups.push(Group { area: area(l, i), size: l.size, items: vec![(n, k)], brackets: pieces(&i.text) }),
            }
            last = Some(k);
        }
    }
    // Marks that touch, or nearly, are one equation; a big bracket reaches further than the line it is set on. What
    // stands inside one without being a word (the equals sign between two matrices) is part of it.
    let mut readable: std::collections::HashSet<(usize, usize)> = Default::default();
    loop {
        let mut changed = false;
        let mut a = 0;
        while a < groups.len() {
            let mut b = a + 1;
            while b < groups.len() {
                let (p, q) = (&groups[a], &groups[b]);
                let s = p.size.max(q.size);
                let (dx, dy) = if p.brackets || q.brackets { (1.0 * s, 1.3 * s) } else { (1.5 * s, 0.4 * s) };
                if p.area.0 < q.area.2 + dx && q.area.0 < p.area.2 + dx && p.area.1 < q.area.3 + dy && q.area.1 < p.area.3 + dy {
                    let q = groups.remove(b);
                    let p = &mut groups[a];
                    (p.area, p.size, p.brackets) = (both(p.area, q.area), s, p.brackets && q.brackets);
                    p.items.extend(q.items);
                    changed = true;
                } else {
                    b += 1;
                }
            }
            a += 1;
        }
        for g in &mut groups {
            let (low, top) = (g.area.1, g.area.3);
            for (n, l) in ls.iter_mut().enumerate().filter(|(_, l)| l.y > low && l.y < top) {
                let y = (l.y, l.size);
                // "a" and "I" are names as often as words: words only beside another word.
                let word = |k: usize| l.items.get(k).is_some_and(|i| !i.dead && is_word(&i.text) && i.text.chars().filter(|c| c.is_alphabetic()).count() > 1);
                let part: Vec<usize> = (0..l.items.len()).filter(|k| !l.items[*k].dead && (!is_word(&l.items[*k].text) || (!word(*k) && !word(k + 1) && !k.checked_sub(1).is_some_and(word)))).collect();
                for k in part {
                    let i = &mut l.items[k];
                    if (i.x + i.end) / 2.0 > g.area.0 - 0.8 * g.size && (i.x + i.end) / 2.0 < g.area.2 + 0.8 * g.size {
                        i.dead = true;
                        readable.insert((n, k));
                        g.area = both(g.area, (i.x, y.0 - 0.35 * y.1, i.end, y.0 + 0.95 * y.1));
                        g.items.push((n, k));
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut gone: Vec<(usize, usize, Option<String>)> = Vec::new();
    let mut back: Vec<(usize, usize)> = Vec::new();
    for g in &mut groups {
        g.items.sort_unstable();
        // The line of words it stands in is where it belongs. Words well to the side are notes, not its sentence.
        let near = |n: usize| ls[n].items.iter().any(|i| !i.dead && i.x < g.area.2 + 2.5 * g.size && i.end > g.area.0 - 2.5 * g.size);
        let mut main: Vec<usize> = g.items.iter().map(|x| x.0).filter(|n| near(*n)).collect();
        main.dedup();
        let at = main.first().map_or(g.items[0], |n| *g.items.iter().find(|x| x.0 == *n).expect("in it"));
        // In two lines of words: two equations run together. Nothing is handed over to compare with, so its marks stay.
        let mut stored: Vec<(String, i8)> = Vec::new();
        for (k, (n, i)) in g.items.iter().enumerate().filter(|_| main.len() < 2) {
            let item = &ls[*n].items[*i];
            let apart = item.space || k == 0 || g.items[k - 1].0 != *n;
            stored.push((format!("{}{}", if apart { " " } else { "" }, item.text), item.level));
        }
        let mut others: Vec<Area> = Vec::new();
        for (n, l) in ls.iter().enumerate().filter(|(_, l)| l.y > g.area.1 - 4.0 * g.size && l.y < g.area.3 + 4.0 * g.size) {
            // Neighbours as one: where a word ends inside its run is only an estimate.
            let mut last = None;
            for (k, i) in l.items.iter().enumerate().filter(|(k, _)| g.items.binary_search(&(n, *k)).is_err()) {
                match others.last_mut() {
                    Some(o) if last.is_some_and(|p| p + 1 == k) && !pieces(&i.text) && i.x - (o as &Area).2 < 2.0 * l.size => o.2 = o.2.max(i.end),
                    _ => others.push((i.x, l.y - if pieces(&i.text) { 2.0 } else { 0.3 } * l.size, i.end, l.y + 0.95 * l.size)),
                }
                last = Some(k);
            }
        }
        if let Some(t) = ask(&Spot { page, area: g.area, size: g.size, stored, others }) {
            gone.extend(g.items.iter().map(|x| (x.0, x.1, (*x == at).then(|| t.clone()))));
        } else {
            // No answer: the page stays as it was, with what could be read of it.
            back.extend(g.items.iter().filter(|x| readable.contains(x)));
        }
    }
    back.into_iter().for_each(|(n, k)| ls[n].items[k].dead = false);
    gone.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    for (n, k, t) in gone {
        let i = &ls[n].items[k];
        let put = t.map(|text| Item { text, level: 0, inner: 0, dead: false, space: true, ..i.clone() });
        ls[n].items.splice(k..=k, put);
    }
    ls.retain(|l| !l.items.is_empty());
}

/// A power or index as it is written. One letter with a number under it is an index (S_30), not a chemical formula.
fn script(t: &str, up: bool, before: &str) -> String {
    let capitals = before.chars().rev().take_while(|c| c.is_alphanumeric() || *c == ')').filter(|c| c.is_uppercase()).count();
    crate::page_html::script(t, up, if capitals > 1 { before } else { "" })
}

/// One line as text.
fn write(items: &[Item]) -> String {
    let mut out = String::new();
    let mut k = 0;
    while k < items.len() {
        let i = &items[k];
        if i.dead {
            while k < items.len() && items[k].dead {
                k += 1;
            }
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push_str(UNREADABLE);
            if k < items.len() && !items[k].text.starts_with(['.', ',', ';', ':']) {
                out.push(' ');
            }
            continue;
        }
        if i.level != 0 {
            let level = i.level;
            let mut t = String::new();
            while k < items.len() && items[k].level == level && !items[k].dead {
                let inner = items[k].inner;
                if inner != 0 {
                    let mut own = String::new();
                    while k < items.len() && items[k].level == level && items[k].inner == inner && !items[k].dead {
                        own.push_str(&items[k].text);
                        k += 1;
                    }
                    t.push_str(&script(&own, inner > 0, &t));
                    continue;
                }
                if items[k].space && !t.is_empty() {
                    t.push(' ');
                }
                t.push_str(&items[k].text);
                k += 1;
            }
            // A small number after the end of a sentence is a footnote's mark, not a power. After a word it may be a
            // unit's power ("metres" squared), so it stays.
            let word_end = out.strip_suffix(['.', ',', ';', ':', '"', '\u{201d}']).is_some_and(|o| o.ends_with(char::is_alphabetic));
            let mark = level > 0 && t.chars().all(|c| c.is_ascii_digit() || ",*\u{2020}\u{2021} ".contains(c)) && word_end;
            if !mark {
                out.push_str(&script(&t, level > 0, &out));
            }
            continue;
        }
        if i.space && !out.is_empty() && !out.ends_with([' ', '(', '[']) {
            out.push(' ');
        }
        out.push_str(&i.text);
        k += 1;
    }
    out.trim().to_string()
}

/// A line's cells: runs of items with a wide gap between them.
fn cells(l: &Line) -> Vec<(f64, f64, String)> {
    let mut out: Vec<(f64, f64, Vec<Item>)> = Vec::new();
    for i in &l.items {
        match out.last_mut() {
            Some(c) if i.x - c.1 < 0.75 * l.size => {
                c.1 = c.1.max(i.end);
                c.2.push(i.clone());
            }
            _ => out.push((i.x, i.end, vec![i.clone()])),
        }
    }
    out.into_iter().map(|(a, z, v)| (a, z, write(&v))).collect()
}

/// Rows from `from` that make a table: three or more lines in a row with two or more cells that fall into columns.
fn table(ls: &[Line], from: usize) -> Option<(usize, String)> {
    let mut rows: Vec<Vec<(f64, f64, String)>> = Vec::new();
    for (n, l) in ls[from..].iter().enumerate() {
        let c = cells(l);
        if c.len() < 2 || l.items.iter().any(|i| i.dead) || (n > 0 && (ls[from + n - 1].y - l.y < 0.0 || ls[from + n - 1].y - l.y > 3.0 * l.size)) {
            break;
        }
        rows.push(c);
    }
    if rows.len() < 3 {
        return None;
    }
    // The columns: where cells of different rows overlap.
    let mut cols: Vec<(f64, f64)> = rows.iter().flatten().map(|c| (c.0, c.1)).collect();
    cols.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut bands: Vec<(f64, f64)> = Vec::new();
    for c in cols {
        match bands.last_mut() {
            Some(b) if c.0 < b.1 => b.1 = b.1.max(c.1),
            _ => bands.push(c),
        }
    }
    if bands.len() < 2 {
        return None;
    }
    let mut out = String::new();
    for (n, r) in rows.iter().enumerate() {
        let mut line = vec![String::new(); bands.len()];
        for c in r {
            let b = bands.iter().position(|b| c.0 >= b.0 && c.1 <= b.1)?;
            if !line[b].is_empty() {
                return None;
            }
            line[b] = c.2.clone();
        }
        out.push_str(&format!("| {} |\n", line.join(" | ")));
        if n == 0 {
            out.push_str(&format!("|{}\n", "---|".repeat(bands.len())));
        }
    }
    Some((rows.len(), out))
}

/// The pages as text: headings, paragraphs, tables, and `UNREADABLE` where an equation was lost.
pub fn text(pages: &[Drawn]) -> String {
    text_with(pages, &mut |_| None)
}

/// `text`, with `ask` given each marked equation to read first.
pub fn text_with(pages: &[Drawn], ask: Ask) -> String {
    // The size most letters have is the text's own; clearly bigger lines are headings.
    let mut sizes: std::collections::BTreeMap<i64, usize> = Default::default();
    for r in pages.iter().flat_map(|p| &p.runs) {
        *sizes.entry((r.size * 2.0).round() as i64).or_default() += r.text.chars().count();
    }
    let body = sizes.iter().max_by_key(|(_, n)| **n).map_or(10.0, |(s, _)| *s as f64 / 2.0);
    let mut out = String::new();
    for (number, page) in pages.iter().enumerate() {
        let page = &build(page);
        let mut ls = lines(page, false);
        find_built(&mut ls, page);
        ask_spots(&mut ls, number, ask);
        let mut gaps: Vec<f64> = ls.windows(2).map(|w| w[0].y - w[1].y).filter(|g| *g > 0.5 * body && *g < 3.0 * body).collect();
        gaps.sort_by(f64::total_cmp);
        let usual = gaps.get(gaps.len() / 2).copied().unwrap_or(1.2 * body);
        let mut k = 0;
        let mut titled = false;
        while k < ls.len() {
            let l = &ls[k];
            let gap = if k > 0 { ls[k - 1].y - l.y } else { f64::MAX };
            if let Some((n, t)) = table(&ls, k) {
                out.push_str(&format!("\n\n{t}\n"));
                k += n;
                titled = false;
                continue;
            }
            let t = write(&l.items);
            let title = l.size > 1.15 * body && t.chars().count() < 120 && t.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !t.contains(UNREADABLE) && !t.contains('\\') && !has_relation(l) && !wordless(l);
            if title {
                if titled && (ls[k - 1].size - l.size).abs() < 0.5 && gap > 0.0 && gap < 1.7 * l.size {
                    out.truncate(out.trim_end().len());
                    out.push(' ');
                    out.push_str(&t);
                } else {
                    out.push_str(&format!("\n\n# {t}"));
                }
                out.push_str("\n\n");
            } else {
                if gap > 1.35 * usual && !out.ends_with("\n\n") {
                    out.push_str("\n\n");
                }
                // Several lines of one lost equation leave one mark.
                if t == UNREADABLE && out.trim_end().ends_with(UNREADABLE) {
                    k += 1;
                    continue;
                }
                out.push_str(&t);
                out.push('\n');
            }
            titled = title;
            k += 1;
        }
    }
    out
}

/// The empty set drawn as a slash over a nought ("/0") where nothing stands before it to be divided.
fn no_member(t: String) -> String {
    if !t.contains("/0") {
        return t;
    }
    let mut out = String::with_capacity(t.len());
    let mut rest = t.as_str();
    while let Some(at) = rest.find("/0") {
        let (before, after) = (&rest[..at], &rest[at + 2..]);
        out.push_str(before);
        let left = before.chars().next_back().is_some_and(|c| " (={,".contains(c)) && before.trim_end().ends_with(|c: char| c.is_alphabetic() || "=\u{2260}\u{222a}\u{2229}\u{2282}\u{2286}({,".contains(c));
        let right = !after.starts_with(|c: char| c.is_alphanumeric() || c == '.' && after[1..].starts_with(|d: char| d.is_ascii_digit()));
        let sum = before.trim_end().chars().rev().take_while(|c| c.is_alphabetic()).count() == 1;
        out.push_str(if left && right && !sum { "\u{2205}" } else { "/0" });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// A stroke drawn through the sign after it (TeX's \\not) and that sign as one: "not equal", "not in".
fn struck(t: String) -> String {
    let t = no_member(t);
    if !t.contains('\u{338}') {
        return t;
    }
    let mut out = String::with_capacity(t.len());
    let mut c = t.chars().peekable();
    while let Some(x) = c.next() {
        if x != '\u{338}' {
            out.push(x);
            continue;
        }
        while c.next_if(|c| *c == ' ').is_some() {}
        match c.next() {
            Some(s) => {
                use unicode_normalization::UnicodeNormalization;
                out.extend([s, '\u{338}'].into_iter().nfc());
            }
            None => out.push(x),
        }
    }
    out
}

/// Words split over two lines put back together ("com-" then "pile"). A hyphen that belongs to the word stays: the
/// document writes that word with its hyphen somewhere else, and never without.
fn rejoined(t: &str) -> String {
    let words: std::collections::HashSet<String> = t.split(|c: char| !(c.is_alphanumeric() || c == '-')).map(str::to_lowercase).collect();
    let lines: Vec<&str> = t.lines().collect();
    let mut out = String::with_capacity(t.len());
    // What of the next line already went on this one.
    let mut taken = 0;
    for (i, l) in lines.iter().enumerate() {
        let went = std::mem::take(&mut taken);
        let l = &l[went..];
        // A line whose only word went up leaves nothing behind.
        if went > 0 && l.is_empty() {
            continue;
        }
        let last = l.rsplit(' ').next().unwrap_or("");
        let next = lines.get(i + 1).map_or("", |n| n.split(' ').next().unwrap_or(""));
        let split = last.strip_suffix('-').filter(|a| !a.is_empty() && a.chars().all(|c| c.is_alphabetic() || c == '-') && next.starts_with(char::is_lowercase));
        if let Some(a) = split {
            let b: String = next.chars().take_while(|c| c.is_alphanumeric() || *c == '-').collect();
            let whole = words.contains(&format!("{a}{b}").to_lowercase());
            let hyphened = words.contains(&format!("{a}-{b}").to_lowercase());
            out.push_str(if hyphened && !whole { l } else { &l[..l.len() - 1] });
            out.push_str(next);
            taken = next.len();
            if lines[i + 1][taken..].starts_with(' ') {
                taken += 1;
            }
        } else {
            out.push_str(l);
        }
        out.push('\n');
    }
    out
}

/// The bytes of a PDF locked with an empty password, unlocked; None when it needs a real one.
pub fn unlocked(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut d = lopdf::Document::load_mem(bytes).ok()?;
    if d.is_encrypted() {
        d.decrypt("").ok()?;
    }
    d.trailer.remove(b"Encrypt");
    let mut out = Vec::new();
    d.save_to(&mut out).ok()?;
    Some(out)
}

/// The text of a PDF's bytes, or why there is none. A PDF locked with no password is opened first.
pub fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    pdf_text_with(bytes, &mut |_| None)
}

/// `pdf_text`, with `ask` given each marked equation to read first.
pub fn pdf_text_with(bytes: &[u8], ask: Ask) -> Result<String, String> {
    use crate::agent::doc_text::pdf_drawn;
    let locked = bytes[bytes.len().saturating_sub(4096)..].windows(8).any(|w| w == b"/Encrypt") || bytes[..bytes.len().min(4096)].windows(8).any(|w| w == b"/Encrypt");
    let opened = if locked { Some(unlocked(bytes).ok_or("the PDF could not be read (it needs a password)")?) } else { None };
    let bytes = opened.as_deref().unwrap_or(bytes);
    let pages = pdf_drawn(bytes).map_err(|e| format!("the PDF could not be read ({})", e.message))?;
    let t = struck(rejoined(&text_with(&pages, ask)));
    let seen = t.chars().filter(|c| !c.is_whitespace()).count();
    let letters = t.chars().filter(|c| c.is_alphanumeric()).count();
    if letters < 2 {
        return Err("the PDF could not be read (no words in it: it is probably pictures of pages)".into());
    }
    if seen >= 20 && letters * 2 < seen {
        return Err("the PDF could not be read (its letters are stored in a way that can't be untangled)".into());
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::doc_text::Run;

    fn run(x: f64, y: f64, size: f64, t: &str) -> Run {
        Run { x, y, w: t.chars().count() as f64 * size * 0.5, size, text: t.into(), parts: false }
    }
    fn read(runs: Vec<Run>, rules: Vec<(f64, f64, f64)>) -> String {
        text(&[Drawn { runs, rules, ..Default::default() }]).trim().to_string()
    }

    #[test]
    fn powers_and_indexes_come_back() {
        let t = read(vec![run(0.0, 100.0, 10.0, "h is 6.626 × 10"), run(75.0, 103.6, 7.0, "\u{2212}34"), run(88.0, 100.0, 10.0, "J s and x"), run(132.0, 98.5, 7.0, "0"), run(140.0, 100.0, 10.0, "too.")], vec![]);
        assert_eq!(t, "h is 6.626 × 10^{-34} J s and x_0 too.");
        let t = read(vec![run(0.0, 100.0, 9.0, "variance d"), run(45.0, 99.0, 6.0, "k"), run(48.0, 100.0, 9.0, ", and xW"), run(84.0, 99.0, 6.0, "1"), run(87.0, 100.0, 9.0, "+ b")], vec![]);
        assert_eq!(t, "variance d_k, and xW_1+ b");
        let t = read(vec![run(0.0, 100.0, 10.0, "This was shown before."), run(110.0, 103.6, 7.0, "3"), run(118.0, 100.0, 10.0, "Then")], vec![]);
        assert_eq!(t, "This was shown before. Then");
    }

    #[test]
    fn a_fraction_comes_back_and_its_words_stay() {
        let t = read(
            vec![run(0.0, 100.0, 10.0, "The speed is"), run(65.0, 100.0, 10.0, "v ="), run(90.0, 106.8, 10.0, "d"), run(90.0, 93.2, 10.0, "t"), run(100.0, 100.0, 10.0, "where d is distance."), run(0.0, 80.0, 10.0, "It took 5 s on the day.")],
            vec![(88.0, 97.0, 102.5)],
        );
        assert_eq!(t, "The speed is v = \\frac{d}{t} where d is distance.\nIt took 5 s on the day.");
    }

    #[test]
    fn a_fraction_in_a_fraction_and_a_root_come_back() {
        let t = read(
            vec![run(0.0, 100.0, 10.0, "x ="), run(20.0, 109.0, 10.0, "a + 1"), run(30.75, 97.5, 7.0, "b"), run(30.75, 89.5, 7.0, "c"), run(60.0, 100.0, 10.0, "+"), run(70.0, 100.0, 10.0, "\u{221a}"), run(76.0, 100.0, 10.0, "2y")],
            vec![(19.0, 46.0, 104.5), (29.7, 35.3, 96.0), (75.0, 86.0, 108.5)],
        );
        assert_eq!(t, "x = \\frac{a + 1}{\\frac{b}{c}} + \\sqrt{2y}");
    }

    #[test]
    fn a_sum_in_columns_is_not_a_fraction() {
        let t = read(vec![run(10.0, 100.0, 10.0, "48"), run(0.0, 88.0, 10.0, "\u{2212}"), run(10.0, 88.0, 10.0, "21"), run(10.0, 74.0, 10.0, "27")], vec![(8.0, 22.0, 84.5)]);
        assert!(!t.contains("frac"), "{t}");
    }

    #[test]
    fn a_table_with_a_line_under_its_head_is_not_a_fraction() {
        let row = |y: f64, c: [&str; 4]| c.into_iter().enumerate().map(|(k, t)| run(k as f64 * 20.0, y, 10.0, t)).collect::<Vec<_>>();
        let t = read([row(100.0, ["+", "0", "1", "2"]), row(88.0, ["0", "0", "1", "2"]), row(76.0, ["1", "1", "2", "0"])].concat(), vec![(-1.0, 66.0, 97.0)]);
        assert!(!t.contains("frac"), "{t}");
    }

    #[test]
    fn a_line_under_a_heading_is_not_a_fraction() {
        let t = read(vec![run(0.0, 100.0, 10.0, "4.3"), run(18.0, 100.0, 10.0, "Mixed Numbers"), run(5.0, 88.0, 10.0, "\u{2022}"), run(15.0, 88.0, 10.0, "Multiply them.")], vec![(0.0, 15.0, 98.8), (18.0, 83.0, 98.8)]);
        assert_eq!(t, "4.3 Mixed Numbers\n\u{2022} Multiply them.");
    }

    #[test]
    fn powers_flattened_onto_the_line_are_marked_not_read_as_numbers() {
        let t = read(vec![run(0.0, 100.0, 10.0, "Find"), run(24.0, 100.0, 10.0, "x"), run(29.0, 100.0, 7.0, "3"), run(36.0, 100.0, 10.0, "here.")], vec![]);
        assert!(t.contains(UNREADABLE) && !t.contains("x3"), "{t}");
        // A number of its own in smaller print is still a number.
        let t = read(vec![run(0.0, 100.0, 10.0, "Find"), run(28.0, 100.0, 7.0, "3"), run(36.0, 100.0, 10.0, "here.")], vec![]);
        assert_eq!(t, "Find 3 here.");
    }

    #[test]
    fn a_marked_equation_is_handed_over_and_an_answer_takes_its_place() {
        let runs = vec![run(0.0, 100.0, 10.0, "Find"), run(24.0, 100.0, 10.0, "x"), run(29.0, 100.0, 7.0, "3"), run(36.0, 100.0, 10.0, "= y"), run(56.0, 100.0, 10.0, "here with care.")];
        let page = Drawn { runs, ..Default::default() };
        let mut seen = String::new();
        let t = text_with(std::slice::from_ref(&page), &mut |s| {
            seen = s.stored.iter().map(|x| x.0.as_str()).collect();
            Some("$$x^3=y$$".into())
        });
        assert!(t.contains("$$x^3=y$$ here with care.") && t.trim().starts_with("Find") && !t.contains(UNREADABLE), "{t}");
        assert!(seen.contains('x') && seen.contains('=') && !seen.contains("Find"), "{seen}");
        // No answer leaves the page as it reads without anyone to ask.
        let t = text_with(std::slice::from_ref(&page), &mut |_| None);
        assert_eq!(t.trim(), text(&[page]).trim());
        assert!(t.contains(UNREADABLE), "{t}");
    }

    #[test]
    fn a_formula_in_big_print_is_not_a_heading() {
        let small = "The rest of this page is set in the size that most of its words are set in.";
        let t = read(vec![run(0.0, 100.0, 14.0, "1 ha = 2.47 ac"), run(0.0, 80.0, 14.0, "1 mi = 1.61 km"), run(0.0, 60.0, 10.0, small)], vec![]);
        assert!(t.contains("1 ha = 2.47 ac") && t.contains("1 mi = 1.61 km") && !t.contains('#'), "{t}");
    }

    #[test]
    fn accents_and_lines_over_letters_come_back() {
        let t = read(vec![run(0.0, 100.0, 10.0, "so +\u{2d9}"), run(20.0, 100.0, 10.0, "x"), run(30.0, 100.0, 10.0, "and"), run(50.0, 100.0, 10.0, "AB"), run(65.0, 100.0, 10.0, "end")], vec![(50.0, 60.0, 108.0)]);
        assert_eq!(t, "so +\\dot{x} and \\overline{AB} end");
    }

    #[test]
    fn the_empty_set_is_told_from_a_division() {
        assert_eq!(no_member("A = /0, and (/0)".into()), "A = \u{2205}, and (\u{2205})");
        assert_eq!(no_member("1/0 or x/0 or 3 /0.5".into()), "1/0 or x/0 or 3 /0.5");
    }

    #[test]
    fn lost_letters_and_pictures_leave_a_mark() {
        let mut lost = run(60.0, 100.0, 10.0, "\u{fffd}");
        lost.parts = true;
        let t = read(vec![run(0.0, 100.0, 10.0, "a radius of"), lost, run(68.0, 100.0, 10.0, "when it is full")], vec![]);
        assert_eq!(t, format!("a radius of {UNREADABLE} when it is full"));
        let page = Drawn { runs: vec![run(0.0, 100.0, 10.0, "a radius of"), run(80.0, 100.0, 10.0, "when it is full")], pictures: vec![(1, 58.0, 97.0, 18.0, 12.0), (2, 0.0, 10.0, 200.0, 80.0)], ..Default::default() };
        assert_eq!(text(&[page]).trim(), format!("a radius of {UNREADABLE} when it is full\n\n\n{PICTURE}"));
    }

    #[test]
    fn split_words_are_joined_and_real_hyphens_stay() {
        assert_eq!(rejoined("hard to com-\npile and mixed-\nmode code, a mixed-mode run\nend"), "hard to compile\nand mixed-mode\ncode, a mixed-mode run\nend\n");
        assert_eq!(rejoined("a com-\npile\n\nThen"), "a compile\n\nThen\n");
        assert_eq!(rejoined("x -\ny\nSARS-\nCoV"), "x -\ny\nSARS-\nCoV\n");
    }

    #[test]
    fn columns_become_rows_with_empty_cells_kept() {
        let row = |y: f64, a: &str, b: &str, c: &str| [(0.0, a), (100.0, b), (200.0, c)].into_iter().filter(|x| !x.1.is_empty()).map(|(x, t)| run(x, y, 10.0, t)).collect::<Vec<_>>();
        let runs = [row(100.0, "Metal", "Melts", "Density"), row(88.0, "Tin", "", "7.3"), row(76.0, "Iron", "1538", "7.87")].concat();
        assert_eq!(read(runs, vec![(0.0, 240.0, 96.0)]), "| Metal | Melts | Density |\n|---|---|---|\n| Tin |  | 7.3 |\n| Iron | 1538 | 7.87 |");
    }

    #[test]
    fn a_damaged_pdf_is_an_error_not_a_crash() {
        assert!(pdf_text(b"not a pdf").is_err());
        assert!(pdf_text(b"%PDF-1.4 broken").is_err());
        assert!(pdf_text(b"").is_err());
    }
}
