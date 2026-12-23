//! A PDF as text the knowledge library can trust. A PDF holds letters and places, not words and equations: read
//! straight through, 10^-34 comes out as 10-34 and a fraction as two loose lines. So every piece is read with its place:
//!
//! - small raised or lowered text is written as a power or an index (10^{-34}, y_1);
//! - text in columns becomes table rows, with an empty cell where the page has one;
//! - what can't be told apart safely (fractions, roots, sums with limits, matrices) is replaced by `UNREADABLE`, so
//!   no fact is ever taken from half an equation. The words around it stay.

use crate::agent::doc_text::Drawn;

/// What stands where an equation was that a PDF doesn't give back.
pub const UNREADABLE: &str = "[equation not readable in this PDF]";

/// A word of a line: where it is, how big, and whether it is part of an equation that can't be read.
#[derive(Debug, Clone)]
struct Item {
    x: f64,
    end: f64,
    text: String,
    /// 0 on the line, 1 raised, -1 lowered.
    level: i8,
    dead: bool,
    /// Whether a space stands before it.
    space: bool,
}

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

/// The page's pieces put on lines, small raised and lowered ones on the line they belong to.
fn lines(page: &Drawn) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut end = 0f64;
    for r in &page.runs {
        let dy = |l: &Line| r.y - l.y;
        let mut level = 0i8;
        let mut dead = r.parts || r.text.chars().any(is_built);
        let mut same = false;
        if let Some(l) = out.last_mut() {
            let d = dy(l);
            let near = r.x > end - 1.2 * l.size && r.x < end + 40.0 * l.size;
            let beside = r.x > end - 1.2 * l.size && r.x < end + 0.9 * l.size;
            // An index can sit as little as a tenth of the letters' size below the line; small capitals sit on it.
            let index = beside && r.size < 0.87 * l.size && d.abs() > 0.04 * l.size;
            if !index && d.abs() < 0.12 * l.size.max(r.size) && near {
                same = true;
                // Bigger letters on the line: they set its size, unless this is one large initial.
                if r.size > l.size * 1.15 && l.items.iter().all(|i| i.level == 0) && l.items.len() < 3 {
                    l.size = r.size;
                }
            } else if !index && d.abs() < 0.12 * l.size.max(r.size) {
                same = false;
            } else if beside && r.size < 0.87 * l.size && d.abs() < 0.75 * l.size {
                same = true;
                level = if d > 0.0 { 1 } else { -1 };
                // A power on a power: too deep to be sure of.
                if r.size < 0.58 * l.size {
                    dead = true;
                }
            } else if beside && l.size < 0.87 * r.size && d.abs() < 0.75 * r.size && l.items.len() <= 3 {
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
        if !same {
            out.push(Line { y: r.y, size: r.size, items: Vec::new() });
            end = r.x;
        }
        let l = out.last_mut().expect("just made");
        let text = plain(&r.text);
        let n = text.chars().count().max(1) as f64;
        let step = r.w / n;
        let mut space = l.items.last().is_some_and(|p| r.x - p.end > 0.15 * l.size) || text.starts_with(char::is_whitespace);
        let mut at = 0f64;
        for w in text.split_inclusive(char::is_whitespace) {
            let len = w.chars().count() as f64;
            let t = w.trim();
            if !t.is_empty() {
                l.items.push(Item { x: r.x + at * step, end: r.x + (at + t.chars().count() as f64) * step, text: t.to_string(), level, dead, space });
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
                if items[k].space && !t.is_empty() {
                    t.push(' ');
                }
                t.push_str(&items[k].text);
                k += 1;
            }
            // A small number after a whole word or a full stop is a footnote's mark, not a power.
            let tail: String = out.chars().rev().take_while(|c| c.is_alphabetic()).collect();
            let mark = level > 0 && t.chars().all(|c| c.is_ascii_digit() || ",*\u{2020}\u{2021} ".contains(c)) && (tail.chars().count() >= 4 || out.ends_with(['.', ',', ';', ':', '"', '\u{201d}']));
            if !mark {
                out.push_str(&crate::page_html::script(&t, level > 0, &out));
            }
            continue;
        }
        if i.space && !out.is_empty() && !out.ends_with(' ') {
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
    // The size most letters have is the text's own; clearly bigger lines are headings.
    let mut sizes: std::collections::BTreeMap<i64, usize> = Default::default();
    for r in pages.iter().flat_map(|p| &p.runs) {
        *sizes.entry((r.size * 2.0).round() as i64).or_default() += r.text.chars().count();
    }
    let body = sizes.iter().max_by_key(|(_, n)| **n).map_or(10.0, |(s, _)| *s as f64 / 2.0);
    let mut out = String::new();
    for page in pages {
        let mut ls = lines(page);
        find_built(&mut ls, page);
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
            let title = l.size > 1.15 * body && t.chars().count() < 120 && t.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !t.contains(UNREADABLE);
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
fn unlocked(bytes: &[u8]) -> Option<Vec<u8>> {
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
    use crate::agent::doc_text::pdf_drawn;
    let locked = bytes[bytes.len().saturating_sub(4096)..].windows(8).any(|w| w == b"/Encrypt") || bytes[..bytes.len().min(4096)].windows(8).any(|w| w == b"/Encrypt");
    let opened = if locked { Some(unlocked(bytes).ok_or("the PDF could not be read (it needs a password)")?) } else { None };
    let bytes = opened.as_deref().unwrap_or(bytes);
    let pages = pdf_drawn(bytes).map_err(|e| format!("the PDF could not be read ({})", e.message))?;
    let t = rejoined(&text(&pages));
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
        text(&[Drawn { runs, rules }]).trim().to_string()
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
    fn a_fraction_is_marked_and_its_words_stay() {
        let t = read(
            vec![run(0.0, 100.0, 10.0, "The speed is"), run(65.0, 100.0, 10.0, "v ="), run(90.0, 106.8, 10.0, "d"), run(90.0, 93.2, 10.0, "t"), run(100.0, 100.0, 10.0, "where d is distance."), run(0.0, 80.0, 10.0, "It took 5 s on the day.")],
            vec![(88.0, 97.0, 102.5)],
        );
        assert!(t.contains(UNREADABLE) && t.contains("The speed is") && t.contains("where") && t.contains("It took 5 s on the day."), "{t}");
        assert!(!t.contains("v =") && !t.contains("\nd\n"), "{t}");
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
