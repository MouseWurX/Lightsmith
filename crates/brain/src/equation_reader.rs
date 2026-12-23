//! Reads equations that the exact PDF reader (pdf_layout.rs) can only mark as unreadable: matrices, sums with limits,
//! systems with a brace. Two small models made for reading pages, GLM-OCR (Zhipu AI, MIT) and PaddleOCR-VL (Baidu,
//! Apache 2.0), each look at a picture of the equation. Either one alone writes a wrong equation now and then that
//! reads fine, so what they say is kept only when
//!
//! 1. both say the same thing, places included (a power is not a digit on the line), and
//! 2. its letters, signs and whole numbers are the ones the PDF stores at that spot.
//!
//! Everything else keeps its mark. That includes every equation with nothing stored behind it to compare with (a
//! picture, a letter no font names), however sure the models look.
//!
//! A book is read in two rounds, so the models never swap back and forth: all its equations with the first model, then
//! those that passed the check with the second.

use crate::agent::doc_text::LOST;
use crate::latex::{self, Node};
use crate::pdf_layout::{pdf_text_with, Spot};
use std::collections::{BTreeMap, HashMap};

/// Dots per point: 200 to the inch, the size both models were tried at.
const SCALE: f32 = 200.0 / 72.0;
/// The words both models were trained to read an equation at.
pub const PROMPT: &str = "Formula Recognition:";
/// An equation taller or wider than this many points is a page of something else.
const MOST: (f64, f64) = (560.0, 400.0);

/// Why an equation kept its mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Left {
    /// A letter or picture there is stored without saying what it is, or nothing is.
    NothingStored,
    /// The page could not be drawn, or the area is no single equation.
    NoPicture,
    /// A model wrote nothing, or something this app can't take apart.
    NotRead,
    /// What a model wrote is not what the PDF stores there.
    NotAsStored,
    /// The two models differ.
    Differ,
}

/// How a book's marked equations went.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub marked: usize,
    pub read: usize,
    pub left: BTreeMap<Left, usize>,
}

/// One of the two models: a picture in, its words out. An error ends the reading of this book (Stop, no room).
pub type Eyes<'a> = &'a mut dyn FnMut(&[u8]) -> Result<String, String>;

/// Left out of the comparison where the PDF has a piece of a bracket that its font doesn't name.
const BRACKETS: &str = "()[]{}|‖⟨⟩⌊⌋⌈⌉";
/// A tall bracket is set from pieces: the one that says which it is, and the rest.
const TALL: &[(char, char)] = &[('⎛', '('), ('⎞', ')'), ('⎡', '['), ('⎤', ']'), ('⎧', '{'), ('⎫', '}')];
/// Accents and lines: PDFs store them in many ways and often not at all. That both models agree is what guards them.
const ACCENTS: &str = "\u{2c6}\u{2dc}\u{af}\u{2c9}\u{2d9}\u{a8}\u{2c7}\u{2d8}\u{b4}`^\u{203e}_";

/// The signs of a reading or of a spot, and the whole numbers in it.
#[derive(Debug, Default, PartialEq)]
struct Bag {
    signs: BTreeMap<char, i32>,
    numbers: BTreeMap<String, i32>,
}

fn bag(s: &[char], brackets: bool) -> Bag {
    let mut out = Bag::default();
    let mut number = String::new();
    let mut end = |n: &mut String| {
        let t = std::mem::take(n);
        let t = t.trim_end_matches('.');
        if !t.is_empty() {
            *out.numbers.entry(t.to_string()).or_default() += 1;
        }
    };
    for (k, c) in s.iter().enumerate() {
        let next = s.get(k + 1).is_some_and(char::is_ascii_digit);
        if c.is_ascii_digit() || (*c == '.' && next && !number.contains('.')) {
            number.push(*c);
        } else {
            end(&mut number);
        }
    }
    end(&mut number);
    for c in s.iter().filter(|c| !c.is_whitespace() && !"….⋮⋱,;".contains(**c) && !ACCENTS.contains(**c) && (brackets || !BRACKETS.contains(**c))) {
        *out.signs.entry(*c).or_default() += 1;
    }
    out
}

/// What the PDF stores at a spot, sign by sign, spelled as the models spell it. None when some of it has no name.
fn stored(s: &Spot) -> Option<(Vec<char>, bool)> {
    let mut out: Vec<char> = Vec::new();
    let mut pieces = false;
    let mut level = 0;
    for (t, l) in &s.stored {
        if t.contains(LOST) || t == crate::pdf_layout::PICTURE {
            return None;
        }
        if *l != level || t.starts_with(' ') {
            out.push(' ');
        }
        level = *l;
        if t.contains('\\') {
            latex::signs(&latex::parse(t), &mut out);
            continue;
        }
        for c in t.chars() {
            if let Some((_, b)) = TALL.iter().find(|(p, _)| *p == c) {
                out.push(*b);
            } else if ('\u{e000}'..='\u{f8ff}').contains(&c) {
                pieces = true;
            } else if ('\u{239b}'..='\u{23b3}').contains(&c) || c == '\u{23d0}' {
                // The middle and the foot of a bracket already counted.
            } else if c == '√' {
                out.push('√');
            } else if c == '\u{338}' {
                out.push(c);
            } else if let Some(c) = latex::sign(c) {
                out.push(c);
            } else {
                out.push(' ');
            }
        }
    }
    // Tall bars are set from short ones, one over another: how many there were can't be told.
    let mut bars = 0;
    for c in out.iter().filter(|c| **c != ' ') {
        bars = if "|‖".contains(*c) { bars + 1 } else { 0 };
        pieces = pieces || bars > 2;
    }
    // Signs drawn as two: a struck one, a long arrow, a minus with a dot over it.
    let mut one: Vec<char> = Vec::with_capacity(out.len());
    for c in out {
        let before = one.iter().rposition(|c| *c != ' ');
        match (before.map(|k| one[k]), c) {
            (Some('\u{338}'), c) if c != ' ' => {
                use unicode_normalization::UnicodeNormalization;
                let k = before.expect("a sign");
                one.truncate(k);
                one.extend([c, '\u{338}'].into_iter().nfc());
            }
            (Some('-' | '|' | '↦'), '→') | (Some('='), '⇒') => {
                // However many pieces its shaft is drawn in.
                let k = before.expect("a sign");
                let shaft = one[k];
                one.truncate(k);
                while one.last().is_some_and(|c| *c == ' ' || *c == shaft) {
                    one.pop();
                }
                // One that starts with a bar is "maps to".
                let maps = shaft == '|' || shaft == '↦' || one.last() == Some(&'↦');
                if one.last() == Some(&'↦') {
                    one.pop();
                }
                one.push(' ');
                one.push(if maps { '↦' } else { c });
            }
            (Some('←'), '-') | (Some('⇐'), '=') => {}
            // TeX draws "is isomorphic to" as one sign over the other.
            (Some('∼'), '=') => {
                let k = before.expect("a sign");
                one[k] = '≅';
            }
            // Three dots in the middle of the line are "and so on", as three on it are.
            (Some('·'), '·') if one[..before.expect("a sign")].iter().rfind(|c| **c != ' ') == Some(&'·') => {
                let k = one[..before.expect("a sign")].iter().rposition(|c| *c == '·').expect("the first of three");
                one.truncate(k);
                one.push(' ');
            }
            _ => one.push(c),
        }
    }
    one.iter().any(|c| c.is_alphanumeric()).then_some((one, !pieces))
}

/// Whether a reading holds exactly what the PDF stores at the spot.
fn as_stored(v: &[Node], s: &Spot) -> bool {
    let Some((there, brackets)) = stored(s) else { return false };
    let mut said = Vec::new();
    latex::signs(v, &mut said);
    let same = |b: bool| bag(&said, b) == bag(&there, b);
    // A bracket set from pieces has no name: then no bracket is compared.
    same(brackets)
}

/// Whether every bracket that opens closes, whichever kind (an interval can open with one and close with another). A
/// brace before the rows of a system stands alone.
fn closed(v: &[Node]) -> bool {
    let mut open = 0i32;
    for (k, n) in v.iter().enumerate() {
        match n {
            Node::Sign('{') if matches!(v.get(k + 1), Some(Node::Grid(r)) if r.len() > 1) && !v[k + 1..].contains(&Node::Sign('}')) => {}
            Node::Sign('(' | '[' | '{' | '⟨' | '⌊' | '⌈') => open += 1,
            Node::Sign(')' | ']' | '}' | '⟩' | '⌋' | '⌉') => open -= 1,
            // Steps under each other open and close within a row, or over several.
            Node::Grid(rows) => {
                let all: Vec<Node> = rows.iter().flatten().flatten().cloned().collect();
                if !closed(&all) {
                    return false;
                }
            }
            Node::Frac(a, b) | Node::Script(a, b) | Node::Root(a, b) => {
                if !closed(a) || !closed(b) {
                    return false;
                }
            }
            Node::Over(_, a) if !closed(a) => return false,
            _ => {}
        }
        if open < 0 {
            return false;
        }
    }
    open == 0
}

/// What one model wrote, taken apart; None when there is nothing in it, something unknown, or half a bracket.
fn taken(t: &str) -> Option<Vec<Node>> {
    let mut v = latex::parse(t);
    while matches!(v.last(), Some(Node::Sign('.' | ',' | ';'))) {
        v.pop();
    }
    (!v.is_empty() && !latex::has_unknown(&v) && closed(&v)).then_some(v)
}

/// The two readings of a spot settled: the equation, or why the mark stays.
pub fn settle(s: &Spot, first: &str, second: &str) -> Result<String, Left> {
    let a = one(s, first)?;
    let b = one(s, second)?;
    if latex::same(&a) != latex::same(&b) {
        return Err(Left::Differ);
    }
    Ok(latex::write(&a))
}

/// One reading held against the PDF.
fn one(s: &Spot, said: &str) -> Result<Vec<Node>, Left> {
    if stored(s).is_none() {
        return Err(Left::NothingStored);
    }
    let mut v = taken(said).ok_or(Left::NotRead)?;
    // A line over or under all of it may be a rule of the page (the line of an inference, a table's edge), and a line
    // is never among the stored letters. The PDF reader writes the ones it is sure of.
    if let [Node::Over(kind @ ("overline" | "underline"), _)] = v[..] {
        if !s.stored.iter().any(|x| x.0.contains(kind)) {
            return Err(Left::NotAsStored);
        }
    }
    if as_stored(&v, s) {
        return Ok(v);
    }
    // PaddleOCR-VL often sets bars around a whole equation that has none. Without them it must match, bars counted.
    if stored(s).is_some_and(|x| x.1) {
        if v.first() == Some(&Node::Sign('|')) {
            v.remove(0);
        }
        while matches!(v.last(), Some(Node::Sign('.' | ',' | ';' | '|'))) {
            v.pop();
        }
        if !v.is_empty() && as_stored(&v, s) {
            return Ok(v);
        }
    }
    Err(Left::NotAsStored)
}

/// Draws the spots of a PDF as pictures (PNG), one page after another. None for a spot that can't be drawn.
pub fn pictures(bytes: &[u8], spots: &[&Spot]) -> Vec<Option<Vec<u8>>> {
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    let none = || spots.iter().map(|_| None).collect::<Vec<_>>();
    let Ok(pdf) = Pdf::new(bytes.to_vec()) else { return none() };
    let mut out = none();
    let mut by_page: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (k, s) in spots.iter().enumerate() {
        by_page.entry(s.page).or_default().push(k);
    }
    let settings = hayro::hayro_interpret::InterpreterSettings::default();
    for (n, mine) in by_page {
        let Some(page) = pdf.pages().get(n) else { continue };
        let (w, h) = page.render_dimensions();
        if !(w > 0.0 && h > 0.0 && w < 3000.0 && h < 3000.0) {
            continue;
        }
        // A new cache for each page: one kept for a whole book grows with it.
        let cache = hayro::RenderCache::new();
        let map = page.initial_transform(true).to_kurbo();
        let pix = hayro::render(page, &cache, &settings, &hayro::RenderSettings::default(), &hayro::PixmapSettings { x_scale: SCALE, y_scale: SCALE, bg_color: WHITE });
        let wide = pix.width() as usize;
        let grey: Vec<u8> = pix.data_as_u8_slice().chunks_exact(4).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect();
        for k in mine {
            out[k] = cut(&grey, wide, spots[k], &|x, y| {
                let p = map * hayro::kurbo::Point::new(x, y);
                (p.x * SCALE as f64, p.y * SCALE as f64)
            });
        }
    }
    out
}

use hayro::hayro_interpret::util::TransformExt as _;

/// One spot cut out of its page: what belongs to other text is painted over, then the picture is trimmed to what is left.
fn cut(page: &[u8], wide: usize, s: &Spot, at: &dyn Fn(f64, f64) -> (f64, f64)) -> Option<Vec<u8>> {
    let high = page.len() / wide.max(1);
    let (x0, y0, x1, y1) = s.area;
    if x1 - x0 > MOST.0 || y1 - y0 > MOST.1 {
        return None;
    }
    let bounds = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let (a, b) = (at(x0, y0), at(x1, y1));
        let q = |v: f64, m: usize| v.clamp(0.0, m as f64) as usize;
        (q(a.0.min(b.0).floor(), wide), q(a.1.min(b.1).floor(), high), q(a.0.max(b.0).ceil(), wide), q(a.1.max(b.1).ceil(), high))
    };
    // Tall signs reach past the lines their letters stand on.
    let (l, t, r, b) = bounds(x0 - 0.7 * s.size, y0 - 1.5 * s.size, x1 + 0.7 * s.size, y1 + 1.5 * s.size);
    if r <= l || b <= t {
        return None;
    }
    let (w, h) = (r - l, b - t);
    let mut px: Vec<u8> = (t..b).flat_map(|y| page[y * wide + l..y * wide + r].iter().copied()).collect();
    let own = bounds(x0, y0, x1, y1);
    for o in &s.others {
        let (ol, ot, or, ob) = bounds(o.0 - 1.0, o.1, o.2 + 1.0, o.3);
        // Inside the equation's own area only what is well within the other text goes, so none of its own signs do.
        let high = (ob - ot) / 6;
        for y in ot.max(t)..ob.min(b) {
            for x in ol.max(l)..or.min(r) {
                let mine = x >= own.0 && x < own.2 && y >= own.1 && y < own.3;
                if !mine || (y > ot + high && y < ob - high) {
                    px[(y - t) * w + x - l] = 255;
                }
            }
        }
    }
    let ink = |x: usize, y: usize| px[y * w + x] < 160;
    // Ink at the very edge, level with the equation: it goes on past what was marked, and half of one is worse than none.
    if (own.1.max(t)..own.3.min(b)).any(|y| (l > 0 && ink(0, y - t)) || (r < wide && ink(w - 1, y - t))) {
        return None;
    }
    let rows: Vec<usize> = (0..h).filter(|y| (0..w).any(|x| ink(x, *y))).collect();
    let cols: Vec<usize> = (0..w).filter(|x| (0..h).any(|y| ink(*x, y))).collect();
    let (top, low, left, right) = (*rows.first()?, *rows.last()?, *cols.first()?, *cols.last()?);
    // Something painted over stands among the equation's own signs: the second row of a system whose brace is one tall
    // sign, a column that was not taken for part of it. Then this is not the whole equation.
    let some = 0.3 * s.size * SCALE as f64;
    for o in &s.others {
        let (ol, ot, or, ob) = bounds(o.0, o.1, o.2, o.3);
        let mid = (ot + ob) / 2;
        if mid > top + t && mid < low + t && (or.min(right + l) as f64 - ol.max(left + l) as f64) > some {
            return None;
        }
    }
    // A white edge, as the models see around an equation on a page.
    const EDGE: usize = 14;
    let (cw, ch) = (right - left + 1 + 2 * EDGE, low - top + 1 + 2 * EDGE);
    let mut out = vec![255u8; cw * ch];
    for y in top..=low {
        let from = (y - top + EDGE) * cw + EDGE;
        out[from..from + right - left + 1].copy_from_slice(&px[y * w + left..y * w + right + 1]);
    }
    Some(png(&out, cw, ch))
}

/// A grey picture as PNG.
fn png(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    let crc = |b: &[u8]| {
        let mut c = !0u32;
        for x in b {
            c ^= *x as u32;
            for _ in 0..8 {
                c = if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut part = |kind: &[u8], body: &[u8]| {
        let mut b = kind.to_vec();
        b.extend_from_slice(body);
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(&b);
        out.extend(crc(&b).to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([8, 0, 0, 0, 0]);
    part(b"IHDR", &head);
    let rows: Vec<u8> = px.chunks(w).flat_map(|r| std::iter::once(0).chain(r.iter().copied())).collect();
    part(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&rows, 6));
    part(b"IEND", b"");
    out
}

/// A PDF's text with its marked equations read by the two models where they can be trusted, and how that went.
/// `told` hears how many equations are done, of how many, in each round.
pub fn read(bytes: &[u8], first: Eyes, second: Eyes, told: &mut dyn FnMut(usize, usize, usize)) -> Result<(String, Tally), String> {
    let mut spots: Vec<Spot> = Vec::new();
    let plain = pdf_text_with(bytes, &mut |s| {
        spots.push(s.clone());
        None
    })?;
    let mut tally = Tally { marked: spots.len(), ..Default::default() };
    let mut say: HashMap<usize, String> = HashMap::new();
    let leave = |why: Left, tally: &mut Tally| *tally.left.entry(why).or_default() += 1;
    let mut open: Vec<usize> = Vec::new();
    for (k, s) in spots.iter().enumerate() {
        if stored(s).is_some() { open.push(k) } else { leave(Left::NothingStored, &mut tally) }
    }
    if open.is_empty() {
        return Ok((plain, tally));
    }
    // A few pages' worth at a time, so a thick book's pictures are never all in memory.
    let mut halves: Vec<(usize, Vec<u8>, Vec<Node>)> = Vec::new();
    for (done, some) in open.chunks(64).enumerate() {
        let drawn = pictures(bytes, &some.iter().map(|k| &spots[*k]).collect::<Vec<_>>());
        for (n, (k, p)) in some.iter().zip(drawn).enumerate() {
            told(1, done * 64 + n, open.len());
            let Some(p) = p else {
                leave(Left::NoPicture, &mut tally);
                continue;
            };
            match one(&spots[*k], &first(&p)?) {
                Ok(v) => halves.push((*k, p, v)),
                Err(why) => leave(why, &mut tally),
            }
        }
    }
    let all = halves.len();
    for (n, (k, p, a)) in halves.into_iter().enumerate() {
        told(2, n, all);
        match one(&spots[k], &second(&p)?) {
            Ok(b) if latex::same(&a) == latex::same(&b) => {
                say.insert(k, latex::write(&a));
            }
            Ok(_) => leave(Left::Differ, &mut tally),
            Err(why) => leave(why, &mut tally),
        }
    }
    tally.read = say.len();
    // The same spots come in the same order again, now with their equations.
    let mut k = 0;
    let text = pdf_text_with(bytes, &mut |_| {
        k += 1;
        say.remove(&(k - 1))
    })?;
    Ok((text, tally))
}

/// Whether the PDF stores something at a spot that a reading can be compared with.
pub fn usable(s: &Spot) -> bool {
    stored(s).is_some()
}

/// Whether one model's reading of a spot is what the PDF stores there.
pub fn passes(s: &Spot, said: &str) -> bool {
    one(s, said).is_ok()
}

/// How a reading differs from what is stored, for people checking this file: signs and numbers, more in it (+) or in the PDF (-).
pub fn explain(s: &Spot, said: &str) -> String {
    let Some((there, brackets)) = stored(s) else { return "nothing stored".into() };
    let mut signs = Vec::new();
    latex::signs(&latex::parse(said), &mut signs);
    let (a, b) = (bag(&signs, brackets), bag(&there, brackets));
    let mut out = String::new();
    for c in a.signs.keys().chain(b.signs.keys()).collect::<std::collections::BTreeSet<_>>() {
        let d = a.signs.get(c).unwrap_or(&0) - b.signs.get(c).unwrap_or(&0);
        if d != 0 {
            out.push_str(&format!("{c}{d:+} "));
        }
    }
    for n in a.numbers.keys().chain(b.numbers.keys()).collect::<std::collections::BTreeSet<_>>() {
        let d = a.numbers.get(n).unwrap_or(&0) - b.numbers.get(n).unwrap_or(&0);
        if d != 0 {
            out.push_str(&format!("n{n}{d:+} "));
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(stored: &[&str]) -> Spot {
        Spot { page: 0, area: (0.0, 0.0, 10.0, 10.0), size: 10.0, stored: stored.iter().map(|t| (t.to_string(), 0)).collect(), others: vec![] }
    }

    #[test]
    fn an_equation_is_kept_only_when_both_agree_and_the_pdf_does_too() {
        let s = spot(&[" A", " =", " ⎡", " ⎣", " 1", " -2", " 0", " 10", " ⎤", " ⎦"]);
        let (a, b) = ("A = \\left[ \\begin{array}{cc} 1 & - 2 \\\\ 0 & 1 0 \\end{array} \\right]", "$$A=\\begin{bmatrix}1&-2\\\\0&10\\end{bmatrix}.$$");
        assert_eq!(settle(&s, a, b).as_deref(), Ok("A = [\\begin{matrix} 1 & -2 \\\\ 0 & 10 \\end{matrix}]"));
        // The same signs in other places.
        assert_eq!(settle(&s, a, "A=\\begin{bmatrix}1&0\\\\-2&10\\end{bmatrix}"), Err(Left::Differ));
        // Both agree on what the page does not say.
        let wrong = "A=\\begin{bmatrix}1&-2\\\\0&70\\end{bmatrix}";
        assert_eq!(settle(&s, wrong, wrong), Err(Left::NotAsStored));
        // A lost minus, a round bracket for a square one, an empty answer.
        assert_eq!(settle(&s, "A=\\begin{bmatrix}1&2\\\\0&10\\end{bmatrix}", a), Err(Left::NotAsStored));
        assert_eq!(settle(&s, "A=\\begin{pmatrix}1&-2\\\\0&10\\end{pmatrix}", a), Err(Left::NotAsStored));
        assert_eq!(settle(&s, "", a), Err(Left::NotRead));
    }

    #[test]
    fn numbers_are_compared_whole() {
        // GLM-OCR once ran (40 15) together into (4015): the same digits, another number.
        let s = spot(&[" (", "40", " 15", ")"]);
        assert_eq!(settle(&s, "(4015)", "(4015)"), Err(Left::NotAsStored));
        assert_eq!(settle(&s, "\\begin{pmatrix}40&15\\end{pmatrix}", "(\\begin{array}{cc}40&15\\end{array})").is_ok(), true);
    }

    #[test]
    fn nothing_stored_means_it_stays_marked() {
        assert_eq!(settle(&spot(&[]), "x^2", "x^2"), Err(Left::NothingStored));
        assert_eq!(settle(&spot(&[" x", "\u{fffd}"]), "x^2", "x^2"), Err(Left::NothingStored));
        // A bracket set from pieces with no letters at all.
        assert_eq!(settle(&spot(&[" ⎡", " ⎣"]), "[", "["), Err(Left::NothingStored));
    }

    #[test]
    fn arrows_and_dots_drawn_in_pieces_are_one_sign() {
        let s = spot(&[" x", " ↦", "-", "→", " 2x"]);
        assert!(settle(&s, "x \\mapsto 2x", "x\\longmapsto 2x").is_ok());
        assert_eq!(settle(&s, "x \\to 2x", "x\\to 2x"), Err(Left::NotAsStored));
        assert!(settle(&spot(&[" A", " -", "-", "→", " B"]), "A \\longrightarrow B", "A\\rightarrow B").is_ok());
        assert!(settle(&spot(&[" G", " ∼", " =", " H"]), "G \\cong H", "G\\cong H").is_ok());
        assert!(settle(&spot(&[" a", " +", " ·", "·", "·", " +", " b"]), "a+\\cdots+b", "a + \\cdots + b").is_ok());
        assert!(settle(&spot(&[" x", " t", " ↦→", " y"]), "x \\xmapsto{t} y", "x\\xmapsto{t}y").is_ok());
    }

    #[test]
    fn a_rule_of_the_page_is_not_a_line_over_the_equation() {
        assert_eq!(settle(&spot(&[" A"]), "\\overline{A}", "\\overline{\\mathfrak{A}}"), Err(Left::NotAsStored));
        assert!(settle(&spot(&[" \\overline{A}"]), "\\overline{A}", "\\bar{A}").is_ok());
        assert!(settle(&spot(&[" z", " =", " w"]), "z = \\overline{w}", "z=\\overline{w}").is_ok());
    }

    #[test]
    fn half_an_equation_is_refused() {
        // The first row of a system: its brace closes nothing and has one row.
        let s = spot(&[" {", " 6x", " -", " 5y", " =", " 27"]);
        assert_eq!(settle(&s, "\\{6x-5y=27", "\\left\\{\\begin{array}{l}6x-5y=27\\end{array}\\right."), Err(Left::NotRead));
        let s = spot(&[" {", " x", " +", " y", " =", " 9", " x", " -", " y", " =", " 2"]);
        assert!(settle(&s, "\\begin{cases}x+y=9\\\\x-y=2\\end{cases}", "\\left\\{\\begin{array}{l}x+y=9\\\\x-y=2\\end{array}\\right.").is_ok());
        assert_eq!(settle(&spot(&[" [", " 1", " -", "2"]), "\\left[\\begin{matrix}1\\\\-2\\end{matrix}\\right.", "[1\\\\-2"), Err(Left::NotRead));
    }

    #[test]
    fn bars_paddle_adds_come_off_and_real_ones_stay() {
        let s = spot(&[" x", " =", " 2"]);
        assert!(settle(&s, "x=2", "\\left|x=2\\right|").is_ok());
        let s = spot(&[" |", "x", "|"]);
        assert_eq!(settle(&s, "|x|", "|x|").as_deref(), Ok("|x|"));
        assert_eq!(settle(&s, "|x|", "x"), Err(Left::NotAsStored));
    }

    #[test]
    fn other_text_is_painted_over_and_a_cut_equation_is_refused() {
        // A white page of 200 by 100 with the equation's ink in the middle and a word's ink beside it.
        let mut page = vec![255u8; 200 * 100];
        let mut ink = |x0: usize, x1: usize, y0: usize, y1: usize| (y0..y1).for_each(|y| (x0..x1).for_each(|x| page[y * 200 + x] = 0));
        ink(80, 100, 40, 60);
        ink(20, 60, 40, 60);
        let at = |x: f64, y: f64| (x, 100.0 - y);
        let s = Spot { page: 0, area: (80.0, 40.0, 100.0, 60.0), size: 10.0, stored: vec![], others: vec![(20.0, 38.0, 62.0, 62.0)] };
        let p = cut(&page, 200, &s, &at).expect("a picture");
        assert_eq!(u32::from_be_bytes(p[16..20].try_into().unwrap()), 20 + 28);
        assert!(p.starts_with(b"\x89PNG"));
        // The same ink going on past what was marked, with nothing known about it.
        let mut wide = page.clone();
        (40..60).for_each(|y| (100..130).for_each(|x| wide[y * 200 + x] = 0));
        assert!(cut(&wide, 200, &s, &at).is_none());
        // Other text between its own signs.
        let s = Spot { others: vec![(82.0, 46.0, 98.0, 54.0)], ..s };
        assert!(cut(&page, 200, &s, &at).is_none());
    }
}
