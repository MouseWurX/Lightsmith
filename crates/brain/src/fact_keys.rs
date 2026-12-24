//! Comparing facts without changing them: the three places where a fact used to be damaged after it was read.
//!
//! - `json_line` reads a model's reply line when it wrote LaTeX with single backslashes. JSON takes `\f` in `\frac`
//!   for a control character and refuses `\alpha` outright, so formulas came out broken or their fact was lost.
//! - `not_in` says which formulas, signed numbers, marked symbols (C++, Na+) and units of a fact its passage doesn't
//!   hold. A formula must be there as it stands, whole; only its spelling may differ (`×` or `\times`, `10⁻³` or
//!   `10^{-3}`).
//! - `name_key` and `value_key` compare names and values for Sort and for disagreements. Case and symbols count where
//!   they carry meaning: MW is not mW, C is not C++, `p > 1` is not `p < 1`, and "1, 2" is not 12.

use serde_json::Value;

/// LaTeX commands that start with a letter JSON gives a meaning of its own after a backslash (b, f, n, r, t, u).
const TEX: &[&str] = &[
    "bar", "because", "begin", "beta", "beth", "between", "bf", "big", "bigcap", "bigcup", "bigg", "biggl", "biggr", "bigl", "bigoplus", "bigotimes", "bigr", "binom", "bm", "bmod", "boldsymbol", "bot", "bowtie", "box", "boxed", "breve", "bullet", "fbox", "flat", "forall", "frac", "frak", "frown", "nabla",
    "natural", "ne", "nearrow", "neg", "neq", "nexists", "ngeq", "ni", "nleq", "nmid", "nolimits", "nonumber", "not", "notin", "nparallel", "nsubseteq", "nu", "nwarrow", "rangle", "rbrace", "rbrack", "rceil", "re", "rfloor", "rho", "right", "rightarrow", "rightharpoonup", "rightleftharpoons", "rm", "rVert",
    "rvert", "tan", "tanh", "tau", "text", "textbf", "textit", "textrm", "tfrac", "therefore", "theta", "tilde", "times", "to", "top", "triangle", "triangleq", "underbrace", "underline", "underset", "unlhd", "uparrow", "upsilon", "uplus", "usepackage", "utilde",
];

/// One reply line as JSON. A line with LaTeX written with single backslashes is read as it was meant.
pub fn json_line(line: &str) -> Option<Value> {
    let c: Vec<char> = line.chars().collect();
    let word = |from: usize| c[from..].iter().take_while(|x| x.is_ascii_alphabetic()).collect::<String>();
    let mut out = String::with_capacity(line.len() + 16);
    // Each backslash: where it is part of an escape JSON knows it stays, else it is doubled.
    let mut raw = false;
    let mut i = 0;
    while i < c.len() {
        if c[i] != '\\' {
            out.push(c[i]);
            i += 1;
            continue;
        }
        let next = c.get(i + 1).copied().unwrap_or(' ');
        let known = match next {
            '"' | '\\' | '/' => true,
            'u' => c.len() > i + 5 && c[i + 2..i + 6].iter().all(char::is_ascii_hexdigit),
            'b' | 'f' | 'n' | 'r' | 't' => !TEX.contains(&word(i + 1).as_str()),
            _ => false,
        };
        if known {
            out.extend(['\\', next]);
            i += 2;
        } else {
            raw = true;
            out.push_str("\\\\");
            i += 1;
        }
    }
    if raw {
        // In a line of single backslashes, two of them are LaTeX's own line break (a matrix's rows), not an escape.
        out = line_breaks(&out);
    }
    serde_json::from_str(&out).ok()
}

/// Doubles each `\\` that stands before no letter, so a matrix's row break survives being read as JSON.
fn line_breaks(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\\' && c.get(i + 1) == Some(&'\\') {
            let alone = c.get(i + 2).is_none_or(|n| n.is_whitespace() || *n == '[');
            out.push_str(if alone { "\\\\\\\\" } else { "\\\\" });
            i += 2;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// Symbols and the LaTeX command each is written as, one spelling for both.
const SAME: &[(&str, &str)] = &[
    ("×", "*"), ("·", "*"), ("⋅", "*"), ("∗", "*"), ("times", "*"), ("cdot", "*"), ("ast", "*"),
    ("≥", ">="), ("⩾", ">="), ("geq", ">="), ("ge", ">="), ("geqslant", ">="), ("gt", ">"),
    ("≤", "<="), ("⩽", "<="), ("leq", "<="), ("le", "<="), ("leqslant", "<="), ("lt", "<"),
    ("≠", "!="), ("neq", "!="), ("ne", "!="),
    ("→", "\\to"), ("rightarrow", "\\to"), ("⟶", "\\to"), ("longrightarrow", "\\to"),
    ("−", "-"), ("–", "-"), ("‐", "-"), ("‑", "-"),
    ("√", "\\sqrt"), ("∞", "\\infty"), ("∑", "\\sum"), ("∏", "\\prod"), ("∫", "\\int"), ("∂", "\\partial"), ("∇", "\\nabla"), ("±", "\\pm"), ("≈", "\\approx"), ("∈", "\\in"), ("∝", "\\propto"), ("ħ", "\\hbar"), ("ℏ", "\\hbar"), ("°", "^{\\circ}"), ("′", "'"), ("prime", "'"),
    ("α", "\\alpha"), ("β", "\\beta"), ("γ", "\\gamma"), ("δ", "\\delta"), ("ε", "\\epsilon"), ("ϵ", "\\epsilon"), ("varepsilon", "\\epsilon"), ("ζ", "\\zeta"), ("η", "\\eta"), ("θ", "\\theta"), ("ϑ", "\\theta"), ("vartheta", "\\theta"), ("ι", "\\iota"), ("κ", "\\kappa"), ("λ", "\\lambda"), ("μ", "\\mu"), ("µ", "\\mu"), ("ν", "\\nu"), ("ξ", "\\xi"), ("π", "\\pi"), ("ρ", "\\rho"), ("σ", "\\sigma"), ("τ", "\\tau"), ("υ", "\\upsilon"), ("φ", "\\phi"), ("ϕ", "\\phi"), ("varphi", "\\phi"), ("χ", "\\chi"), ("ψ", "\\psi"), ("ω", "\\omega"),
    ("Γ", "\\Gamma"), ("Δ", "\\Delta"), ("∆", "\\Delta"), ("Θ", "\\Theta"), ("Λ", "\\Lambda"), ("Ξ", "\\Xi"), ("Π", "\\Pi"), ("Σ", "\\Sigma"), ("Φ", "\\Phi"), ("Ψ", "\\Psi"), ("Ω", "\\Omega"), ("Ω", "\\Omega"),
];
/// Commands that only change how something looks; with their braces they are left out.
const LOOKS: &[&str] = &["mathrm", "mathbf", "mathit", "mathsf", "mathcal", "mathbb", "boldsymbol", "bm", "text", "textrm", "textbf", "textit", "operatorname", "rm", "bf"];
const NOTHING: &[&str] = &["left", "right", "displaystyle", "textstyle", "quad", "qquad", "limits", "nolimits", "big", "Big", "bigg", "Bigg", "bigl", "bigr", "Bigl", "Bigr", "biggl", "biggr"];

const UP: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻";
const DOWN: &str = "₀₁₂₃₄₅₆₇₈₉₊₋";
const PLAIN: &str = "0123456789+-";

fn plain_script(c: char) -> Option<(char, char)> {
    UP.chars().position(|x| x == c).map(|i| ('^', i)).or_else(|| DOWN.chars().position(|x| x == c).map(|i| ('_', i))).and_then(|(m, i)| Some((m, PLAIN.chars().nth(i)?)))
}

/// Superscript and subscript characters as `^{...}` and `_{...}`, and every minus sign as "-".
fn flat(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut open: Option<char> = None;
    for c in s.chars() {
        let p = plain_script(c);
        if open.is_some() && p.map(|x| x.0) != open {
            out.push('}');
            open = None;
        }
        match p {
            Some((mark, d)) => {
                if open.is_none() {
                    out.extend([mark, '{']);
                    open = Some(mark);
                }
                out.push(d);
            }
            None if matches!(c, '\u{2212}' | '\u{2010}' | '\u{2011}') => out.push('-'),
            None => out.push(c),
        }
    }
    if open.is_some() {
        out.push('}');
    }
    out
}

/// A formula in one spelling: no spaces, `$` or sizing commands, one name for each symbol, scripts in braces. Case
/// is kept.
pub fn squash(s: &str) -> String {
    let c: Vec<char> = flat(s).chars().collect();
    let same = |w: &str| SAME.iter().find(|x| x.0 == w).map(|x| x.1);
    let mut out = String::new();
    // For each brace open: whether it is written out.
    let mut braces: Vec<bool> = Vec::new();
    let mut hide_next = false;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        i += 1;
        match ch {
            '\\' => {
                let w: String = c[i..].iter().take_while(|x| x.is_ascii_alphabetic()).collect();
                if w.is_empty() {
                    match c.get(i) {
                        Some('\\') => out.push(';'),
                        Some(x) if matches!(x, '{' | '}' | '%' | '#' | '_' | '&' | '|') => out.extend(['\\', *x]),
                        _ => {}
                    }
                    i += 1;
                    continue;
                }
                i += w.len();
                if LOOKS.contains(&w.as_str()) {
                    hide_next = true;
                } else if NOTHING.contains(&w.as_str()) {
                } else if let Some(t) = same(&w) {
                    out.push_str(t);
                } else {
                    out.push('\\');
                    out.push_str(match w.as_str() { "dfrac" | "tfrac" => "frac", w => w });
                }
            }
            '{' => {
                braces.push(!hide_next);
                if !hide_next {
                    out.push('{');
                }
                hide_next = false;
            }
            '}' => {
                if braces.pop().unwrap_or(true) {
                    out.push('}');
                }
            }
            '^' | '_' => {
                out.push(ch);
                while c.get(i).is_some_and(|x| x.is_whitespace()) {
                    i += 1;
                }
                let sign = c.get(i).is_some_and(|x| matches!(x, '-' | '+')) as usize;
                let digits = c[(i + sign).min(c.len())..].iter().take_while(|x| x.is_ascii_digit()).count();
                let take = if digits > 0 { sign + digits } else { usize::from(c.get(i).is_some_and(|x| x.is_alphanumeric() || *x == '*')) };
                if take > 0 {
                    let inside: String = c[i..i + take].iter().collect();
                    out.push('{');
                    out.push_str(same(&inside).unwrap_or(&inside));
                    out.push('}');
                    i += take;
                }
            }
            '$' | '&' | '~' => {}
            x if x.is_whitespace() => {}
            // Written with two characters: >=, <=, !=.
            x => match same(x.encode_utf8(&mut [0; 4])) {
                Some(t) => out.push_str(t),
                None => out.push(x),
            },
        }
    }
    out
}

/// Whether text is written as maths: a command, a power, an index, a relation or an operator sign.
pub fn formula_like(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    c.iter().enumerate().any(|(i, x)| match x {
        '^' | '_' | '=' | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '∑' | '∏' | '∫' | '√' | '∂' | '∇' | '∈' | '∝' | '→' => true,
        '\\' => c.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()),
        x => plain_script(*x).is_some(),
    })
}

/// The maths in a field: each `$...$`, else each run of words that aren't plain language.
fn formulas(field: &str) -> Vec<String> {
    let parts: Vec<&str> = field.split('$').collect();
    if parts.len() >= 3 && parts.len() % 2 == 1 {
        return parts.iter().skip(1).step_by(2).map(|s| s.to_string()).filter(|s| formula_like(s)).collect();
    }
    const SHORT: &[&str] = &["is", "of", "if", "to", "at", "in", "on", "by", "or", "as", "an", "be", "we", "so", "no", "it"];
    let mut out = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    for w in field.split_whitespace().chain([""]) {
        let bare = w.trim_matches(|c: char| c.is_ascii_punctuation());
        let plain = w.is_empty() || (!w.contains('\\') && !formula_like(w) && bare.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'') && (bare.chars().count() >= 3 || SHORT.contains(&bare.to_lowercase().as_str())) && !["sin", "cos", "tan", "log", "exp", "max", "min", "det", "mod", "lim"].contains(&bare));
        if !plain {
            run.push(w);
            continue;
        }
        if run.iter().any(|w| formula_like(w)) {
            out.push(run.join(" ").trim_matches([',', ';', '.', ':']).to_string());
        }
        run.clear();
    }
    out
}

/// Whether formula `f` is in `hay` (both squashed), whole: not a piece cut out of a longer one.
fn whole(f: &str, hay: &str) -> bool {
    if f.is_empty() {
        return true;
    }
    hay.match_indices(f).any(|(at, _)| {
        let after = hay[at + f.len()..].trim_start_matches(')');
        let before = &hay[..at];
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        // A number or a power carrying on, or a term that belongs to it.
        !after.starts_with(['+', '-', '*', '/', '^', '_', '{'])
            && !after.starts_with("[equationnotreadable")
            && !(digit(f.chars().last()) && (digit(after.chars().next()) || (after.starts_with('.') && digit(after.chars().nth(1)))))
            && !(before.ends_with(['*', '/', '^', '_', '+', '\\']) || (before.ends_with('-') && !f.starts_with('-')))
            && !(digit(f.chars().next()) && (digit(before.chars().last()) || before.ends_with('.')))
    })
}

/// Numbers with their sign: Some(true) is negative, Some(false) positive, None when a dash before it may be either
/// ("CO-2", "m-3").
fn signed(s: &str) -> Vec<(String, Option<bool>)> {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let r = R.get_or_init(|| regex::Regex::new(r"(?:[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?").expect("a fixed pattern"));
    let s = flat(s);
    r.find_iter(&s)
        .map(|m| {
            let before = s[..m.start()].trim_end_matches(' ');
            let tight = before.len() == m.start();
            let sign = match before.strip_suffix('-') {
                None => {
                    let b = before.to_lowercase();
                    Some(b.ends_with("minus") || b.ends_with("negative"))
                }
                Some(rest) => {
                    let gap = rest.ends_with(' ');
                    match rest.trim_end().chars().last() {
                        None => Some(true),
                        // "5-10", "x - 3", "b)-4": between two values it is a range or a subtraction.
                        Some(c) if c.is_ascii_digit() && !gap => Some(false),
                        Some(c) if c.is_alphanumeric() || matches!(c, ')' | ']' | '}') => if gap && tight { Some(true) } else if gap { Some(false) } else { None },
                        Some(_) => Some(true),
                    }
                }
            };
            let n = m.as_str().replace(',', "").to_lowercase();
            (n.parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| format!("{x}")).unwrap_or(n), sign)
        })
        .collect()
}

/// Words of a value that end in a symbol which is part of the name: C++, C#, Na+, Cl-.
fn marked(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| w.trim_matches([',', ';', '.', ':', '(', ')', '"', '\'']))
        .filter(|w| w.ends_with(['+', '#', '-']) && w.chars().next().is_some_and(char::is_alphabetic) && w.chars().count() <= 12)
        .map(str::to_string)
        .collect()
}

fn bare(s: &str) -> String {
    flat(s).replace(['^', '{', '}', '_', '$'], "")
}

/// What a fact's `fields` (thing, property, value, scope) and `unit` say in symbols that `passage` doesn't.
pub fn not_in(fields: &[&str], unit: &str, passage: &str) -> Vec<String> {
    let mut missing = Vec::new();
    let hay = squash(passage);
    let nums = signed(passage);
    let bare_hay = bare(passage);
    for f in fields {
        if f.to_lowercase().contains("equation not readable") {
            missing.push("an equation that could not be read".to_string());
        }
        for x in formulas(f) {
            if !whole(&squash(&x), &hay) {
                missing.push(x);
            }
        }
        for (n, sign) in signed(f) {
            let here: Vec<Option<bool>> = nums.iter().filter(|p| p.0 == n).map(|p| p.1).collect();
            // A number that isn't there at all is `check_fact`'s to name.
            if let (Some(neg), false) = (sign, here.is_empty()) {
                if !here.iter().any(|h| h.is_none_or(|h| h == neg)) {
                    missing.push(if neg { format!("-{n}") } else { format!("{n} without its minus sign") });
                }
            }
        }
        for w in marked(f) {
            let b = bare(&w);
            let ends = |rest: &str| !rest.starts_with(['+', '#']);
            if !bare_hay.match_indices(&b).any(|(at, _)| ends(&bare_hay[at + b.len()..])) {
                missing.push(w);
            }
        }
    }
    // A short unit whose letters are there only in another case is another unit (mW and MW).
    let u = unit.trim();
    if !u.is_empty() && u.chars().count() <= 3 && u.chars().all(char::is_alphabetic) {
        let words: Vec<&str> = passage.split(|c: char| !c.is_alphabetic()).filter(|w| w.to_lowercase() == u.to_lowercase()).collect();
        if !words.is_empty() && !words.contains(&u) {
            missing.push(u.to_string());
        }
    }
    missing
}

const SMALL: &[&str] = &["a", "an", "the", "of", "in", "on", "at", "to", "by", "or", "is", "as", "if", "it"];

/// Text as compared, keeping what carries meaning: symbols always, and case in formulas and in one and two letter
/// words (V and v, Co and CO). Other words compare in lower case, "light-fighter" as "light fighter".
pub fn name_key(s: &str) -> String {
    if formula_like(s) {
        return squash(s);
    }
    let c: Vec<char> = flat(s).chars().collect();
    let letter = |i: Option<&char>| i.is_some_and(|c| c.is_alphabetic());
    let t: String = c.iter().enumerate().map(|(i, x)| if *x == '-' && i > 0 && letter(c.get(i - 1)) && c.get(i + 1).is_some_and(|n| n.is_alphanumeric()) { ' ' } else { *x }).collect();
    t.split_whitespace()
        .map(|w| w.trim_matches(['"', '\'', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}']))
        .map(|w| if w.ends_with("...") { w } else { w.trim_end_matches(['.', ';', ':']) })
        .filter(|w| !w.is_empty())
        .map(|w| if w.chars().filter(|c| c.is_alphabetic()).count() > 2 || SMALL.contains(&w.to_lowercase().as_str()) { w.to_lowercase() } else { w.to_string() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A unit as compared: written-out words in any case, symbols exactly (MW is not mW), powers in one spelling.
pub fn unit_key(u: &str) -> String {
    let u = u.trim();
    if u.chars().all(|c| c.is_alphabetic() || c.is_whitespace()) && u.split_whitespace().any(|w| w.chars().count() > 3) {
        return u.to_lowercase();
    }
    squash(u)
}

/// A value with its unit as compared: numbers as numbers (9.81 and 9.810, 1,000 and 1000), else `name_key`.
pub fn value_key(value: &str, unit: &str) -> String {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let grouped = R.get_or_init(|| regex::Regex::new(r"^[+-]?[0-9]{1,3}(?:[, \u{2009}\u{202f}\u{a0}][0-9]{3})+(?:\.[0-9]+)?$").expect("a fixed pattern"));
    let v = flat(value.trim());
    let n = if grouped.is_match(&v) { v.replace(|c: char| c == ',' || c.is_whitespace(), "") } else { v };
    let v = n.parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| format!("{x}")).unwrap_or_else(|| name_key(value));
    format!("{v} {}", unit_key(unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(line: &str) -> String {
        json_line(line).unwrap_or_else(|| panic!("{line}"))["value"].as_str().unwrap().to_string()
    }

    #[test]
    fn latex_with_single_backslashes_is_read_as_meant() {
        assert_eq!(v(r#"{"value":"\frac{a}{b} \times \theta"}"#), r"\frac{a}{b} \times \theta");
        assert_eq!(v(r#"{"value":"\alpha + \beta \nu"}"#), r"\alpha + \beta \nu");
        assert_eq!(v(r#"{"value":"\\frac{a}{b}"}"#), r"\frac{a}{b}");
        assert_eq!(v(r#"{"value":"\begin{matrix} 1 & 2 \\ 3 & 4 \end{matrix}"}"#), r"\begin{matrix} 1 & 2 \\ 3 & 4 \end{matrix}");
        assert_eq!(v(r#"{"value":"\\begin{matrix} 1 \\\\ 3 \\end{matrix}"}"#), r"\begin{matrix} 1 \\ 3 \end{matrix}");
        // Real escapes stay what they are.
        assert_eq!(v(r#"{"value":"a \"b\" \u00e9 c\/d\tE"}"#), "a \"b\" é c/d\tE");
        assert!(json_line("not json").is_none());
    }

    #[test]
    fn one_formula_in_two_spellings_is_the_same() {
        assert_eq!(squash("$6.6 \\times 10^{-34}$"), squash("6.6 × 10⁻³⁴"));
        assert_eq!(squash("E = mc^2"), squash("E=mc^{2}"));
        assert_eq!(squash(r"\left( \mathrm{d}x \right) \geq \pi"), squash("(dx) ≥ π"));
        assert_ne!(squash(r"\frac{1}{23}"), squash(r"\frac{12}{3}"));
        assert_ne!(squash("V=IR"), squash("v=ir"));
        assert_ne!(squash("x^{2}3"), squash("x^{23}"));
    }

    fn bad(value: &str, unit: &str, passage: &str) -> Vec<String> {
        not_in(&[value], unit, passage)
    }

    #[test]
    fn a_changed_sign_or_formula_is_caught_and_a_true_one_passes() {
        for (value, passage) in [
            ("6.626 × 10^-34", "h is $6.626 \\times 10^{-34}$ J s."),
            ("-38.8", "Mercury melts at −38.8 C."),
            ("38.8", "a rise of 38.8 C"),
            ("F = ma", "The law is $F = ma$, where m is mass."),
            ("$F = ma$", "The law is F = ma (Newton)."),
            ("n > 2", "for every n > 2 it fails"),
            ("5-10", "from 5–10 days"),
            ("-40", "it freezes at minus 40"),
            ("3", "x-3 is a root"),
            ("Na+", "The ion Na^{+} is small"),
            ("C++", "written in C++."),
        ] {
            assert_eq!(bad(value, "", passage), Vec::<String>::new(), "{value} in {passage}");
        }
        for (value, passage) in [
            ("10^3", "about 10^{-3} m"),
            ("38.8", "Mercury melts at −38.8 C."),
            ("-38.8", "a rise of 38.8 C"),
            ("F = m/a", "The law is $F = ma$."),
            ("f = ma", "The law is $F = ma$."),
            ("y = x^2", "Here $y = x^2 + 1$."),
            ("E = mc", "Einstein's $E = mc^2$."),
            ("n < 2", "for every n > 2 it fails"),
            ("Na-", "The ion Na^{+} is small"),
            ("C++", "written in C."),
            ("v = d/t", "v = [equation not readable in this PDF]"),
        ] {
            assert!(!bad(value, "", passage).is_empty(), "{value} in {passage}");
        }
        assert_eq!(bad("5", "MW", "It gives 5 mW."), vec!["MW".to_string()]);
        assert!(bad("5", "mW", "It gives 5 mW.").is_empty());
        assert!(bad("5", "C", "It is 5 degrees Celsius.").is_empty());
    }

    #[test]
    fn keys_keep_what_carries_meaning() {
        for (a, b) in [("C", "C++"), ("C", "C#"), ("Na+", "Na-"), ("p > 1", "p < 1"), ("V=IR", "v=ir"), ("Co", "CO"), ("g", "G")] {
            assert_ne!(name_key(a), name_key(b), "{a} / {b}");
        }
        for (a, b) in [("Water", "water"), ("RCC", "rcc"), ("Light-fighter", "light fighter"), ("The end.", "the end"), ("x²", "x^2")] {
            assert_eq!(name_key(a), name_key(b), "{a} / {b}");
        }
        assert_ne!(value_key("5", "MW"), value_key("5", "mW"));
        assert_ne!(value_key("1, 2", ""), value_key("12", ""));
        assert_ne!(value_key("3 4", ""), value_key("34", ""));
        assert_eq!(value_key("1,000", "Days"), value_key("1000.0", "days"));
        assert_eq!(value_key("299 792 458", "m/s"), value_key("299792458", "m/s"));
        assert_eq!(value_key("9.81", "m/s²"), value_key("9.810", "m/s^2"));
    }
}
