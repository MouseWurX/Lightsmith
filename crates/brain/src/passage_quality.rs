//! Passage quality (the knowledge pipeline correction, handoff 47; ported from Bob PR 493, 13 Dec 2026). Text a reader
//! got wrong but that still reads cleanly: a formula the sentence talks about that isn't there, superscripts run
//! together, a sentence cut off by a heading, or junk from a scan. Each passage gets a score from 0 to 1 that goes with
//! its facts into Lightwell; under `LOW_QUALITY` a fact is shown as low confidence. Passages are still read: a fact
//! from damaged text is marked, not thrown away. Bob also routes such pages to OCR through Docling; Lightsmith's PDF
//! reader is its own Rust one, so that part waits for an OCR reader here.

/// Facts from a passage scoring under this are shown to the model as low confidence.
pub const LOW_QUALITY: f64 = 0.7;

/// The note a low-confidence fact carries.
pub const LOW_NOTE: &str = " (low confidence: read from text that may be damaged)";

/// The note for a fact of quality `q`, or "".
pub fn low_note(q: f64) -> &'static str {
    if q < LOW_QUALITY {
        LOW_NOTE
    } else {
        ""
    }
}

fn math_marks() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| {
        regex::Regex::new(r"\$\$|\\\[|<math|\\(?:frac|sum|sqrt|int|prod|lim|cdot|leq?|geq?|in|mathbb|mathrm|alpha|beta|pi)\b|[=∫∑∏√≤≥≠≈≡∈∉⊂⊆⊃∪∩→↦∀∃∞±×÷∂∇^_]|\b[a-zA-Z]\s?\(\s?[a-z]\s?\)\s?=").expect("a fixed pattern")
    })
}

fn math_hints() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"(?i)\b(?:formula|equation|theorem|lemma|where|then|hence|thus|given by|shown|follows|since|so that)\b").expect("a fixed pattern"))
}

/// Maths the reader dropped: a longer passage that talks like maths (three or more of "where", "hence", "given by"...)
/// with no maths in it at all.
pub fn stripped_math(text: &str) -> bool {
    let s = text.trim();
    s.chars().count() >= 200 && !math_marks().is_match(s) && math_hints().find_iter(s).count() >= 3
}

/// A sentence cut off by a heading: a line with no closing mark followed by a "#" heading line.
pub fn orphan_fragment(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.len() < 3 {
        return false;
    }
    lines.windows(2).any(|w| !w[0].ends_with(['.', ';', ':', '?', '!', ')', ']', '|']) && !w[0].starts_with('#') && w[1].starts_with('#'))
}

/// Two or more superscript digits in a row that no one writes: all but a power of ten (10⁻¹², 10²³) and a unit's
/// negative power (m⁻³, mol⁻¹). After Bob's pattern `(?<!10)(?<!10⁻)[⁻⁰¹²³⁴⁵⁶⁷⁸⁹]{2,}`, which also took units for damage.
pub fn superscript_soup(text: &str) -> bool {
    const SUP: &str = "⁻⁰¹²³⁴⁵⁶⁷⁸⁹";
    let c: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let n = c[i..].iter().take_while(|x| SUP.contains(**x)).count();
        if n >= 2 {
            let minus = usize::from(c[i] == '⁻');
            let digits = n - minus;
            let ten = i >= 2 && c[i - 2..i] == ['1', '0'];
            let unit = minus == 1 && i >= 1 && (c[i - 1].is_alphabetic() || c[i - 1] == ')');
            if !(ten || unit) || digits > 2 || c[i + minus..i + n].contains(&'⁻') {
                return true;
            }
        }
        i += n.max(1);
    }
    false
}

/// Text that came out as junk: control or private-use characters, or almost nothing readable.
pub fn garbled_text(text: &str) -> bool {
    let non_ws: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if non_ws.is_empty() {
        return true;
    }
    let bad = non_ws.iter().filter(|&&c| c == '\u{FFFD}' || ('\u{E000}'..='\u{F8FF}').contains(&c) || c.is_control()).count();
    if bad >= 3 && bad as f64 / non_ws.len() as f64 > 0.05 {
        return true;
    }
    let readable = non_ws.iter().filter(|c| c.is_ascii_alphanumeric()).count();
    non_ws.len() >= 20 && (readable as f64) / (non_ws.len() as f64) < 0.25
}

/// Whether a page would need reading again by OCR: any of the damage marks.
pub fn needs_ocr(text: &str) -> bool {
    garbled_text(text) || stripped_math(text) || orphan_fragment(text) || superscript_soup(text)
}

/// The damage marks a passage carries, by name.
pub fn passage_damage(text: &str) -> Vec<&'static str> {
    let checks: [(&str, fn(&str) -> bool); 4] = [("garbled", garbled_text), ("stripped maths", stripped_math), ("orphan fragment", orphan_fragment), ("superscript soup", superscript_soup)];
    checks.iter().filter(|(_, f)| f(text)).map(|(n, _)| *n).collect()
}

/// 1.0 is clean. `ocr`: the passage came from a page read again by OCR (it keeps its own marks, but loses nothing
/// for having been sent).
pub fn passage_quality(text: &str, ocr: bool) -> f64 {
    let mut q: f64 = 1.0;
    if garbled_text(text) {
        q -= 0.6;
    }
    if stripped_math(text) {
        q -= 0.3;
    }
    if orphan_fragment(text) {
        q -= 0.3;
    }
    if superscript_soup(text) {
        q -= 0.2;
    }
    if !ocr && needs_ocr(text) {
        q -= 0.2;
    }
    (q.max(0.0) * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAN: &str = "Water boils at 100 degrees Celsius at a pressure of one standard atmosphere. Its density at 4 degrees Celsius is 1000 kilograms per cubic metre.";

    #[test]
    fn clean_text_scores_full_and_carries_no_note() {
        assert_eq!(passage_quality(CLEAN, false), 1.0);
        assert!(passage_damage(CLEAN).is_empty());
        assert_eq!(low_note(1.0), "");
    }

    #[test]
    fn each_kind_of_damage_is_found() {
        let talk = "The energy of the system is given by the formula below, where the mass is the rest mass and the speed is that of light. Hence the energy grows with the mass, and thus a small mass holds a great deal of energy, as shown by the experiments that follow since then.";
        assert!(stripped_math(talk));
        assert!(!stripped_math(&format!("{talk} E = mc^2")), "maths that is there is not missing");
        assert!(orphan_fragment("Some text here.\nThe result holds for every\n# Chapter 2\nMore."));
        assert!(!orphan_fragment("Some text here.\nIt holds.\n# Chapter 2\nMore."));
        assert!(superscript_soup("x²³ and y"));
        assert!(!superscript_soup("Avogadro's number is 6.022 × 10²³ and Planck's is 6.6 × 10⁻³⁴."), "powers of ten are fine");
        assert!(garbled_text("\u{FFFD}\u{FFFD}\u{FFFD} ab"));
        assert!(garbled_text("   "));
        for f in [stripped_math, orphan_fragment, superscript_soup, garbled_text] {
            assert!(!f(CLEAN));
        }
    }

    #[test]
    fn damage_lowers_the_score_and_low_scores_get_the_note() {
        let soup = "x²³ and y are the terms of the sum we use below in each case.";
        assert_eq!(passage_quality(soup, false), 0.6);
        assert!(!low_note(0.6).is_empty());
        assert_eq!(passage_quality(soup, true), 0.8);
    }
}
