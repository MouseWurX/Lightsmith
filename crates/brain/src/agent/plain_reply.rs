//! The final answer in plain words (Bob's plain-reply.js; the owner, Dec 10 2026), for every model: no em or en dashes, no
//! chatbot opener or closer, no filler phrase, and a plain word for the usual inflated ones. Code, links and quoted
//! lines stay exactly as they are. Style that needs judgement stays with the model's own instructions.

use super::jsre;
use fancy_regex::{Captures, Regex};
use std::sync::OnceLock;

/// What stays as it is: fenced and inline code, a link's target, a bare address, a quoted line.
const KEEP: &str = r"```[\s\S]*?(?:```|\z)|`[^`\n]*`|\]\([^)\n]*\)|https?://\S+|(?m:^[ \t]*>.*$)";
const OPENER: &str = r"^(?:(?:great|good|excellent|fantastic) (?:question|idea|point)|absolutely|certainly|of course|sure thing)[!.,]\s+";
const CLOSER: &str = r"\n*[ \t]*(?:i hope (?:this|that) helps|hope (?:this|that) helps|let me know if [^\n.!?]*|feel free to [^\n.!?]*|happy to help[^\n.!?]*|don't hesitate to [^\n.!?]*)[.!]?[ \t]*[\u{1F642}\u{1F60A}\u{1F44D}]?\s*$";
const FILLER: &str = r"\b(?:it(?:'s| is) worth noting that|it(?:'s| is) important to note that|it should be noted that|needless to say,?)\s+";

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("plain reply pattern"))
}

fn upper_first(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_uppercase)
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `s` with a capital first letter when it starts with a plain word: "this.cfg", "npm_x" and "a/b" are names and stay.
fn cap_word(s: &str) -> String {
    static WORD: OnceLock<Regex> = OnceLock::new();
    if re(&WORD, r"^\s*[a-z][a-z']*(?:[\s,;:!?)]|\.(?:\s|\z)|\z)").is_match(s).unwrap_or(false) {
        let at = s.len() - s.trim_start().len();
        format!("{}{}", &s[..at], cap(&s[at..]))
    } else {
        s.to_string()
    }
}

/// A word swapped for a plain one, with the capital it had.
fn like(was: &str, now: &str) -> String {
    if upper_first(was) { cap(now) } else { now.to_string() }
}

fn dashes(t: &str) -> String {
    let t = jsre::replace_js(r"(\d)[ \t]*[–—][ \t]*(\d)", "g", t, "$1-$2"); // 3–5 is a range
    let t = jsre::replace_js(r"(\|[ \t]*)[–—](?=[ \t]*\|)", "g", &t, "$1-"); // an empty table cell
    let t = jsre::replace_js(r"(^|\n)([ \t]*)–[ \t]+", "g", &t, "$1$2- "); // a list written with en dashes
    let t = jsre::replace_js(r"(^|\n)([ \t]*)—[ \t]*", "g", &t, "$1$2");
    let t = jsre::replace_js(r"[ \t]*—[ \t]*(?=\n|$)", "g", &t, "");
    let t = jsre::replace(r"[ \t]*—[ \t]*", "g", &t, ", ");
    let t = jsre::replace(r"[ \t]+–[ \t]+", "g", &t, ", ");
    let t = jsre::replace_js(r"([^\s–])–([^\s–])", "g", &t, "$1-$2");
    let t = jsre::replace_js(r", ([.,;:!?])", "g", &t, "$1");
    jsre::replace(",,", "g", &t, ",")
}

fn swaps(t: &str) -> String {
    static USE: OnceLock<Regex> = OnceLock::new();
    static DELVE: OnceLock<Regex> = OnceLock::new();
    static ORDER: OnceLock<Regex> = OnceLock::new();
    static SEAMLESS: OnceLock<Regex> = OnceLock::new();
    let verb = |c: &Captures, forms: [&str; 4]| {
        let end = c.iter().skip(1).flatten().next().map(|m| m.as_str().to_lowercase()).unwrap_or_default();
        like(&c[0], match end.as_str() { "es" => forms[1], "ed" => forms[2], "ing" => forms[3], _ => forms[0] })
    };
    let t = re(&USE, r"(?i)\butiliz(e|es|ed|ing)\b|\bleverag(e|es|ed|ing)\b(?=\s+(?:the|a|an|this|that|these|those|its|their|our|your|my|his|her|[a-z]+'s)\b)")
        .replace_all(t, |c: &Captures| verb(c, ["use", "uses", "used", "using"]))
        .into_owned();
    let t = re(&DELVE, r"(?i)\bdelv(e|es|ed|ing) into\b").replace_all(&t, |c: &Captures| verb(c, ["look at", "looks at", "looked at", "looking at"])).into_owned();
    let t = re(&ORDER, r"(?i)\bin order to\b").replace_all(&t, |c: &Captures| like(&c[0], "to")).into_owned();
    // A seamless texture is a kind of texture, not a boast.
    re(&SEAMLESS, r"(?i)\bseamless(ly)?\b(?!\s+(?:\w+\s+)?(?:textures?|tiles?|tiling|patterns?|loops?|looping|backgrounds?)\b)")
        .replace_all(&t, |c: &Captures| like(&c[0], if c.get(1).is_some() { "smoothly" } else { "smooth" }))
        .into_owned()
}

/// Filler phrases go; a sentence that started with one starts with a capital again.
fn filler(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t.to_string();
    static F: OnceLock<Regex> = OnceLock::new();
    while let Ok(Some(m)) = re(&F, &format!("(?i){FILLER}")).find(&rest) {
        out.push_str(&rest[..m.start()]);
        let after = &rest[m.end()..];
        rest = if upper_first(m.as_str()) { cap_word(after) } else { after.to_string() };
    }
    out + &rest
}

/// The answer in plain words. An answer that is nothing but an opener or a closer stays as it is.
pub fn plain(text: &str) -> String {
    if text.trim().is_empty() {
        return text.to_string();
    }
    static K: OnceLock<Regex> = OnceLock::new();
    let prose = |t: &str| filler(&swaps(&dashes(t)));
    // Kept pieces stand as one mark each while the words around them change, so a dash at a piece's edge is still read
    // beside it.
    let keep: Vec<(usize, usize)> = re(&K, KEEP).find_iter(text).flatten().map(|m| (m.start(), m.end())).collect();
    const MARK: char = '\u{E000}';
    if text.contains(MARK) {
        return text.to_string();
    }
    let mut masked = String::new();
    let mut at = 0;
    for (a, b) in &keep {
        masked.push_str(&text[at..*a]);
        masked.push(MARK);
        at = *b;
    }
    masked.push_str(&text[at..]);
    let mut out = prose(&masked);
    if let Some(m) = jsre::first(OPENER, "i", &out) {
        let n = m[0].as_ref().map_or(0, |w| w.1.len());
        out = cap_word(&out[n..]);
    }
    for _ in 0..2 {
        out = jsre::replace(CLOSER, "i", &out, "");
    }
    let mut pieces = keep.iter();
    let mut whole = String::new();
    for ch in out.chars() {
        match ch {
            MARK => {
                if let Some((a, b)) = pieces.next() {
                    whole.push_str(&text[*a..*b]);
                }
            }
            c => whole.push(c),
        }
    }
    if whole.trim().is_empty() { text.to_string() } else { whole }
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn dashes_read_as_plain_punctuation() {
        assert_eq!(plain("It works — mostly."), "It works, mostly.");
        assert_eq!(plain("Pages 3–5."), "Pages 3-5.");
        assert_eq!(plain("The Paris–Lyon line – the fast one – is shut."), "The Paris-Lyon line, the fast one, is shut.");
        assert_eq!(plain("| a | — |\n| – | b |"), "| a | - |\n| - | b |");
        assert_eq!(plain("Two things:\n– one\n– two"), "Two things:\n- one\n- two");
        assert_eq!(plain("He said so\n— Ada"), "He said so\nAda");
    }

    #[test]
    fn code_links_and_quotes_stay_as_they_are() {
        for t in ["Run:\n```\na — b\n```", "Use `x — y` and https://a.b/c–d", "> utilize it — now", "See [the page](https://a.b/x–y)"] {
            assert_eq!(plain(t), t);
        }
        assert_eq!(plain("`a` — the first"), "`a`, the first");
    }

    #[test]
    fn openers_closers_and_filler_go() {
        assert_eq!(plain("Great question! The port is 8080."), "The port is 8080.");
        assert_eq!(plain("Great question! it works."), "It works.");
        assert_eq!(plain("Saved it.\n\nLet me know if you need anything else!"), "Saved it.");
        assert_eq!(plain("In order to save, I utilized the cache. It's worth noting that it is fast."), "To save, I used the cache. It is fast.");
        assert_eq!(plain("However, it's worth noting that it is fast."), "However, it is fast.");
    }

    #[test]
    fn plain_text_and_names_are_unchanged() {
        for t in ["Done. 3 files saved.", "Let me know if you need anything!", "this.cfg is part of your paste. app.js loads it.", "Use a tool, e.g. a hammer. ok", "A seamless wood texture.", "", "  "] {
            assert_eq!(plain(t), t);
        }
        assert_eq!(plain("Seamless setup. Leverage the cache; leverage is high."), "Smooth setup. Use the cache; leverage is high.");
    }
}
