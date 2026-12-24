//! MathML read back as LaTeX, for pages that carry no LaTeX of their own (OpenStax's books, page_html.rs). The shape of
//! the equation is what matters: a fraction stays a fraction, a power a power, a matrix its rows.

use crate::page_html::{attr, end_of, entities, Token};

const LETTERS: &[(char, &str)] = &[
    ('α', "alpha"), ('β', "beta"), ('γ', "gamma"), ('δ', "delta"), ('ε', "varepsilon"), ('ϵ', "epsilon"), ('ζ', "zeta"), ('η', "eta"), ('θ', "theta"), ('ϑ', "vartheta"), ('ι', "iota"), ('κ', "kappa"), ('λ', "lambda"), ('μ', "mu"), ('µ', "mu"),
    ('ν', "nu"), ('ξ', "xi"), ('π', "pi"), ('ρ', "rho"), ('ς', "varsigma"), ('σ', "sigma"), ('τ', "tau"), ('υ', "upsilon"), ('φ', "varphi"), ('ϕ', "phi"), ('χ', "chi"), ('ψ', "psi"), ('ω', "omega"), ('Γ', "Gamma"), ('Δ', "Delta"), ('∆', "Delta"),
    ('Θ', "Theta"), ('Λ', "Lambda"), ('Ξ', "Xi"), ('Π', "Pi"), ('Σ', "Sigma"), ('Φ', "Phi"), ('Ψ', "Psi"), ('Ω', "Omega"), ('ℏ', "hbar"), ('ℓ', "ell"), ('∞', "infty"), ('∂', "partial"), ('∇', "nabla"), ('∅', "emptyset"),
    ('×', "times"), ('÷', "div"), ('±', "pm"), ('∓', "mp"), ('⋅', "cdot"), ('·', "cdot"), ('≤', "leq"), ('≥', "geq"), ('≠', "neq"), ('≈', "approx"), ('≡', "equiv"), ('∼', "sim"), ('≅', "cong"), ('∝', "propto"), ('∈', "in"), ('∉', "notin"),
    ('⊂', "subset"), ('⊆', "subseteq"), ('⊃', "supset"), ('⊇', "supseteq"), ('∪', "cup"), ('∩', "cap"), ('∧', "wedge"), ('∨', "vee"), ('¬', "neg"), ('∀', "forall"), ('∃', "exists"), ('→', "to"), ('⟶', "to"), ('←', "leftarrow"), ('↔', "leftrightarrow"),
    ('⇒', "Rightarrow"), ('⇔', "Leftrightarrow"), ('⇌', "rightleftharpoons"), ('↦', "mapsto"), ('∑', "sum"), ('∏', "prod"), ('∫', "int"), ('∬', "iint"), ('∮', "oint"), ('…', "dots"), ('⋯', "cdots"), ('⋮', "vdots"), ('⋱', "ddots"), ('∘', "circ"), ('⊥', "perp"),
    ('∥', "parallel"), ('⊕', "oplus"), ('⊗', "otimes"), ('⟨', "langle"), ('⟩', "rangle"), ('〈', "langle"), ('〉', "rangle"), ('⌈', "lceil"), ('⌉', "rceil"), ('⌊', "lfloor"), ('⌋', "rfloor"), ('∴', "therefore"), ('∠', "angle"), ('≪', "ll"), ('≫', "gg"), ('‖', "|"),
];
const FUNCTIONS: &[&str] = &["sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth", "log", "ln", "exp", "lim", "max", "min", "sup", "inf", "det", "dim", "gcd", "ker", "deg", "arg", "limsup", "liminf"];

/// Characters as LaTeX: Greek letters and operators by name, LaTeX's own marks escaped, invisible ones left out.
fn chars(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\u{2061}'..='\u{2064}' | '\u{200b}' | '\u{feff}' => {}
            '\u{2212}' => out.push('-'),
            '\u{a0}' | '\u{2002}'..='\u{200a}' => out.push(' '),
            '{' | '}' | '%' | '#' | '&' | '$' | '_' => {
                out.push('\\');
                out.push(c);
            }
            '\\' => out.push_str("\\backslash "),
            '\u{2032}' => out.push('\''),
            '\u{2033}' => out.push_str("''"),
            _ => match LETTERS.iter().find(|(k, _)| *k == c) {
                Some((_, n)) => {
                    out.push('\\');
                    out.push_str(n);
                    if n.chars().all(char::is_alphabetic) {
                        out.push(' ');
                    }
                }
                None => out.push(c),
            },
        }
    }
    out
}

/// One element's parts: each a run of tokens (an element, or a text).
fn parts(t: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            Token::Open { .. } => {
                let e = end_of(t, i);
                out.push(&t[i..e]);
                i = e;
            }
            Token::Text(s) if !s.trim().is_empty() => {
                out.push(&t[i..i + 1]);
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

fn inside(t: &[Token]) -> &[Token] {
    if t.len() < 2 {
        return &[];
    }
    let end = if matches!(t.last(), Some(Token::Close(_))) { t.len() - 1 } else { t.len() };
    &t[1..end]
}

fn plain(t: &[Token]) -> String {
    t.iter().filter_map(|x| if let Token::Text(s) = x { Some(entities(s)) } else { None }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parts one after another, with a space only where two commands or letters would run together.
fn join(v: impl IntoIterator<Item = String>) -> String {
    let mut out = String::new();
    for s in v {
        // "\alpha " followed by "}" needs no space; "\alpha" followed by a letter does, and has it.
        out.push_str(&s);
    }
    out
}

fn group(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() == 1 { s.to_string() } else { format!("{{{s}}}") }
}

/// What a power or index hangs on: a single letter, number or command as it is, anything longer in braces.
fn base(s: &str) -> String {
    let s = s.trim();
    let one = s.chars().count() <= 1 || s.chars().all(|c| c.is_ascii_digit() || c == '.') || (s.starts_with('\\') && s[1..].chars().all(char::is_alphabetic));
    // A closing bracket carries the power itself, as people write (a+b)^2.
    if one || s.ends_with([')', ']']) { s.to_string() } else { format!("{{{s}}}") }
}

fn all(t: &[Token]) -> String {
    join(parts(t).into_iter().map(one))
}

fn one(t: &[Token]) -> String {
    let (name, attrs) = match t.first() {
        Some(Token::Open { name, attrs, .. }) => (name.as_str(), attrs),
        Some(Token::Text(s)) => return chars(entities(s).trim()),
        _ => return String::new(),
    };
    let kids = || parts(inside(t));
    let k = |i: usize| kids().get(i).map(|x| one(x)).unwrap_or_default();
    match name {
        "mi" | "ci" => {
            let s = plain(inside(t));
            let l = s.to_lowercase();
            if FUNCTIONS.contains(&l.as_str()) && s == l {
                return format!("\\{l} ");
            }
            let bold = attr(attrs, "mathvariant").contains("bold");
            let c = chars(&s);
            if bold {
                format!("\\mathbf{{{}}}", c.trim())
            } else if s.chars().count() > 1 && s.chars().all(char::is_alphabetic) {
                format!("\\mathrm{{{}}}", c.trim())
            } else {
                c
            }
        }
        "mn" => chars(&plain(inside(t))),
        "mo" => {
            let s = plain(inside(t));
            if FUNCTIONS.contains(&s.as_str()) { format!("\\{s} ") } else if s.chars().count() > 1 && s.chars().all(char::is_alphabetic) { format!("\\ \\mathrm{{{s}}}\\ ") } else { chars(&s) }
        }
        "mtext" | "ms" => {
            let s: String = inside(t).iter().filter_map(|x| if let Token::Text(s) = x { Some(entities(s)) } else { None }).collect();
            let s = s.replace(['\u{a0}', '\n', '\t'], " ");
            if s.trim().is_empty() { " ".into() } else if s.trim().chars().any(char::is_alphabetic) { format!("\\text{{{}}}", s.replace('{', "\\{").replace('}', "\\}").replace('%', "\\%")) } else { chars(&s) }
        }
        "mspace" => " ".into(),
        "mfrac" => format!("\\frac{{{}}}{{{}}}", k(0).trim(), k(1).trim()),
        "msqrt" => format!("\\sqrt{{{}}}", all(inside(t)).trim()),
        "mroot" => format!("\\sqrt[{}]{{{}}}", k(1).trim(), k(0).trim()),
        "msup" => format!("{}^{}", base(&k(0)), group(&k(1))),
        "msub" => format!("{}_{}", base(&k(0)), group(&k(1))),
        "msubsup" => format!("{}_{}^{}", base(&k(0)), group(&k(1)), group(&k(2))),
        "munderover" => format!("{}_{}^{}", base(&k(0)), group(&k(1)), group(&k(2))),
        "munder" => {
            let (b, u) = (k(0), k(1));
            match u.trim() {
                "_" | "\\_" | "\u{332}" | "\u{af}" | "\u{2015}" => format!("\\underline{{{}}}", b.trim()),
                "\u{23df}" => format!("\\underbrace{{{}}}", b.trim()),
                u if ["\\lim", "\\sum", "\\prod", "\\int", "\\max", "\\min", "\\sup", "\\inf", "\\underbrace"].iter().any(|o| b.trim().starts_with(o)) => format!("{}_{}", b.trim(), group(u)),
                u => format!("\\underset{{{u}}}{{{}}}", b.trim()),
            }
        }
        "mover" => {
            let (b, o) = (k(0), k(1));
            let b = b.trim();
            match o.trim() {
                "\u{af}" | "\u{203e}" | "\u{2015}" | "\u{305}" | "-" | "_" | "\\_" | "\u{2013}" => format!("\\overline{{{b}}}"),
                "^" | "\u{2c6}" | "\u{302}" => format!("\\hat{{{b}}}"),
                "~" | "\u{2dc}" | "\\sim" => format!("\\tilde{{{b}}}"),
                "\\to" | "\u{20d7}" | "\u{21c0}" => format!("\\vec{{{b}}}"),
                "." | "\u{2d9}" => format!("\\dot{{{b}}}"),
                "\u{a8}" | ".." => format!("\\ddot{{{b}}}"),
                "\u{23de}" => format!("\\overbrace{{{b}}}"),
                o if ["\\sum", "\\prod", "\\int", "\\overbrace"].iter().any(|x| b.starts_with(x)) => format!("{b}^{}", group(o)),
                o => format!("\\overset{{{o}}}{{{b}}}"),
            }
        }
        "mmultiscripts" => {
            let v = kids();
            let is = |x: &[Token], n: &str| matches!(x.first(), Some(Token::Open { name, .. }) if name == n);
            let cut = v.iter().position(|x| is(x, "mprescripts")).unwrap_or(v.len());
            let scripts = |v: &[&[Token]]| -> String {
                v.chunks(2)
                    .map(|p| {
                        let s = |i: usize, m: char| p.get(i).filter(|x| !is(x, "none")).map(|x| one(x)).filter(|x| !x.trim().is_empty()).map(|x| format!("{m}{}", group(&x))).unwrap_or_default();
                        format!("{}{}", s(0, '_'), s(1, '^'))
                    })
                    .collect()
            };
            let before = scripts(v.get(cut + 1..).unwrap_or(&[]));
            let after = scripts(v.get(1..cut).unwrap_or(&[]));
            format!("{}{}{after}", if before.is_empty() { String::new() } else { format!("{{}}{before}") }, base(&k(0)))
        }
        "mtable" => {
            let rows: Vec<String> = kids().into_iter().map(|r| parts(inside(r)).into_iter().map(|c| one(c).trim().to_string()).collect::<Vec<_>>().join(" & ")).collect();
            format!("\\begin{{matrix}} {} \\end{{matrix}}", rows.join(" \\\\ "))
        }
        "mfenced" => {
            let has = |n: &str| attrs.iter().any(|(k, _)| k == n);
            let open = if has("open") { attr(attrs, "open") } else { "(" };
            let close = if has("close") { attr(attrs, "close") } else { ")" };
            let seps: Vec<char> = if has("separators") { attr(attrs, "separators").chars().filter(|c| !c.is_whitespace()).collect() } else { vec![','] };
            let mut out = chars(open);
            for (i, x) in kids().into_iter().enumerate() {
                if i > 0 {
                    if let Some(s) = seps.get(i - 1).or(seps.last()) {
                        out.push(*s);
                    }
                }
                out.push_str(&one(x));
            }
            out + &chars(close)
        }
        "semantics" | "maction" => k(0),
        "annotation" | "annotation-xml" | "mphantom" | "none" | "mprescripts" => String::new(),
        _ => all(inside(t)),
    }
}

/// The LaTeX of a <math> element, one line.
pub fn latex(t: &[Token]) -> String {
    one(t).split_whitespace().collect::<Vec<_>>().join(" ").replace(" }", "}").replace("{ ", "{")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(s: &str) -> String {
        latex(&crate::page_html::tokens(&format!("<math>{s}</math>")))
    }

    #[test]
    fn shapes_survive() {
        assert_eq!(tex("<mi>x</mi><mo>=</mo><mfrac><mrow><mo>−</mo><mi>b</mi><mo>±</mo><msqrt><msup><mi>b</mi><mn>2</mn></msup><mo>−</mo><mn>4</mn><mi>a</mi><mi>c</mi></msqrt></mrow><mrow><mn>2</mn><mi>a</mi></mrow></mfrac>"), r"x=\frac{-b\pm \sqrt{b^2-4ac}}{2a}");
        assert_eq!(tex("<msup><mn>10</mn><mrow><mo>&#x2212;</mo><mn>34</mn></mrow></msup>"), "10^{-34}");
        assert_eq!(tex("<munderover><mo>&#8721;</mo><mrow><mi>k</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover><msub><mi>a</mi><mi>k</mi></msub>"), r"\sum_{k=1}^na_k");
        assert_eq!(tex("<mo>[</mo><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>3</mn></mtd></mtr><mtr><mtd><mn>2</mn></mtd><mtd><mn>5</mn></mtd></mtr></mtable><mo>]</mo>"), r"[\begin{matrix} 1 & 3 \\ 2 & 5 \end{matrix}]");
        assert_eq!(tex("<mover><mi>v</mi><mo>→</mo></mover><mo>⋅</mo><mover accent='true'><mi>n</mi><mo>^</mo></mover>"), r"\vec{v}\cdot \hat{n}");
        assert_eq!(tex("<munder><mo>lim</mo><mrow><mi>x</mi><mo>→</mo><mn>0</mn></mrow></munder><mi>sin</mi><mi>θ</mi><mroot><mi>x</mi><mn>3</mn></mroot>"), r"\lim_{x\to 0}\sin \theta \sqrt[3]{x}");
        assert_eq!(tex("<mmultiscripts><mi>U</mi><mprescripts/><mn>92</mn><mn>238</mn></mmultiscripts>"), "{}_{92}^{238}U");
        assert_eq!(tex("<mi>F</mi><mo>=</mo><mn>5</mn><mtext> N at 20%</mtext><mfenced open='[' close=']'><mi>a</mi><mi>b</mi></mfenced>"), r"F=5\text{N at 20\%}[a,b]");
    }
}
