// Bob's JavaScript regular expressions, run as JavaScript reads them. The honesty and loop checks (said-done.js,
// honest.js, verify.js, answer-checks.js, loop-help.js) are long JS patterns with lookbehinds and lookaheads; they are
// copied here as written in his source and turned into fancy-regex patterns by `js`, so each one matches exactly what
// his does, instead of hand-written matchers that would drift.
//
// What changes in the turning: JS's \b, \w and \d are ASCII (with or without the u flag), so they become ASCII classes
// and lookarounds; a JS `.` stops at \n, \r, U+2028 and U+2029; \uXXXX becomes \x{XXXX}; `[` and the set operators
// inside a class are escaped. The i, m and s flags become inline flags. Anything else is passed on as it is.

use fancy_regex::Regex;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const W: &str = "0-9A-Za-z_";

/// One JS pattern (`source`, `flags`) in fancy-regex syntax.
pub fn translate(src: &str, flags: &str) -> String {
    let wb = format!("(?:(?<=[{W}])(?![{W}])|(?<![{W}])(?=[{W}]))");
    let nwb = format!("(?:(?<=[{W}])(?=[{W}])|(?<![{W}])(?![{W}]))");
    let dot_all = flags.contains('s');
    let mut out = String::new();
    if flags.contains('i') {
        out.push_str("(?i)");
    }
    if flags.contains('m') {
        out.push_str("(?m)");
    }
    let c: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut class = false;
    let mut class_start = false;
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() {
            let n = c[i + 1];
            i += 2;
            match n {
                'b' if !class => out.push_str(&wb),
                'b' => out.push_str("\\x08"),
                'B' if !class => out.push_str(&nwb),
                'w' => out.push_str(if class { W } else { "[0-9A-Za-z_]" }),
                'W' if !class => out.push_str("[^0-9A-Za-z_]"),
                'd' => out.push_str(if class { "0-9" } else { "[0-9]" }),
                'D' if !class => out.push_str("[^0-9]"),
                '/' => out.push('/'),
                'u' if i < c.len() && c[i] == '{' => {
                    let end = c[i..].iter().position(|&x| x == '}').map(|p| i + p).unwrap_or(c.len() - 1);
                    out.push_str(&format!("\\x{{{}}}", c[i + 1..end].iter().collect::<String>()));
                    i = end + 1;
                }
                'u' if i + 4 <= c.len() && c[i..i + 4].iter().all(|x| x.is_ascii_hexdigit()) => {
                    out.push_str(&format!("\\x{{{}}}", c[i..i + 4].iter().collect::<String>()));
                    i += 4;
                }
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            class_start = false;
            continue;
        }
        if class {
            match ch {
                ']' if !class_start => class = false,
                '[' | '&' | '~' => out.push('\\'),
                '-' if c.get(i + 1) == Some(&'-') => out.push('\\'),
                _ => {}
            }
            class_start = ch == '^' && class_start;
            out.push(ch);
            i += 1;
            continue;
        }
        match ch {
            '[' => {
                class = true;
                class_start = true;
                out.push('[');
                if c.get(i + 1) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
            }
            '.' if !dot_all => out.push_str("[^\\n\\r\\x{2028}\\x{2029}]"),
            '.' => out.push_str("(?s:.)"),
            _ => out.push(ch),
        }
        i += 1;
    }
    out
}

/// The compiled pattern for a JS `source` and `flags`, made once and kept.
pub fn js(src: &str, flags: &str) -> &'static Regex {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), &'static Regex>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut m = cache.lock().unwrap();
    let key = (src.to_string(), flags.to_string());
    if let Some(r) = m.get(&key) {
        return r;
    }
    let pat = translate(src, flags);
    let r: &'static Regex = Box::leak(Box::new(Regex::new(&pat).unwrap_or_else(|e| panic!("a JS pattern that doesn't compile ({e}): {src}"))));
    m.insert(key, r);
    r
}

/// `re.test(text)`.
pub fn test(src: &str, flags: &str, text: &str) -> bool {
    js(src, flags).is_match(text).unwrap_or(false)
}

/// `text.match(re)` (not global): the whole match and its groups, by byte offsets.
pub fn first(src: &str, flags: &str, text: &str) -> Option<Vec<Option<(usize, String)>>> {
    let caps = js(src, flags).captures(text).ok()??;
    Some((0..caps.len()).map(|g| caps.get(g).map(|m| (m.start(), m.as_str().to_string()))).collect())
}

/// `text.matchAll(re)`: each match's whole text and groups.
pub fn all(src: &str, flags: &str, text: &str) -> Vec<Vec<Option<(usize, String)>>> {
    let re = js(src, flags);
    let mut out = Vec::new();
    for caps in re.captures_iter(text).flatten() {
        out.push((0..caps.len()).map(|g| caps.get(g).map(|m| (m.start(), m.as_str().to_string()))).collect());
    }
    out
}

/// `text.replace(re, with)` with a plain replacement (global when `flags` has g).
pub fn replace(src: &str, flags: &str, text: &str, with: &str) -> String {
    let re = js(src, flags);
    if flags.contains('g') {
        re.replace_all(text, fancy_regex::NoExpand(with)).to_string()
    } else {
        re.replace(text, fancy_regex::NoExpand(with)).to_string()
    }
}

/// `text.replace(re, with)` with JavaScript's replacement patterns: `$1`..`$99`, `$&` and `$$`. (`replace` above
/// takes `with` as plain text.)
pub fn replace_js(src: &str, flags: &str, text: &str, with: &str) -> String {
    let mut w = String::new();
    let mut it = with.chars().peekable();
    while let Some(c) = it.next() {
        if c != '$' {
            w.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('$') => {
                it.next();
                w.push_str("$$");
            }
            Some('&') => {
                it.next();
                w.push_str("${0}");
            }
            Some(d) if d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(d) = it.peek().copied().filter(char::is_ascii_digit) {
                    if n.len() == 2 {
                        break;
                    }
                    n.push(d);
                    it.next();
                }
                w.push_str(&format!("${{{n}}}"));
            }
            _ => w.push_str("$$"),
        }
    }
    let re = js(src, flags);
    if flags.contains('g') {
        re.replace_all(text, w.as_str()).to_string()
    } else {
        re.replace(text, w.as_str()).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacements_expand_as_javascript() {
        assert_eq!(replace_js(r"(a)(b)", "g", "abab", "$2$1-$&-$$"), "ba-ab-$ba-ab-$");
    }

    #[test]
    fn js_edges_are_ascii() {
        assert!(test(r"\bI've\b", "i", "So I've done it"));
        assert!(test(r"\bcaf\b", "", "café"), "JS's \\b is ASCII: é is not a word character, so caf ends a word");
        assert!(test(r"(?<![\p{L}\p{N}_])été(?![\p{L}\p{N}_])", "iu", "un été chaud"));
        assert!(!test(r"a.b", "", "a\nb"));
        assert!(test(r"[\w-]+\.md", "i", "my-notes.md"));
        assert!(test(r"[‘’]", "", "it\u{2019}s"));
        assert_eq!(replace(r"\s+", "g", "a  b\n c", " "), "a b c");
    }
}
