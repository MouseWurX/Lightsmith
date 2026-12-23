//! LaTeX as the two equation readers write it (equation_reader.rs), taken apart so two readings can be compared by what
//! they say and not by how they are spaced, and written out again one way.
//!
//! Fonts, sizes and spacing are dropped. What changes the meaning stays: powers and indexes, fractions, roots, lines and
//! accents over letters, brackets, and the rows and columns of a matrix.

use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Sign(char),
    /// Letters that make one word: \sin, \text{if}.
    Word(String),
    Frac(Vec<Node>, Vec<Node>),
    Root(Vec<Node>, Vec<Node>),
    /// Index, then power, on what stands before.
    Script(Vec<Node>, Vec<Node>),
    /// \overline, \hat, \vec...
    Over(&'static str, Vec<Node>),
    /// Rows of cells.
    Grid(Vec<Vec<Vec<Node>>>),
    /// A command this file doesn't know. Its reading is never kept.
    Unknown(String),
}
use Node::*;

/// Commands that are one sign.
const SIGNS: &[(&str, char)] = &[
    ("alpha", 'α'), ("beta", 'β'), ("gamma", 'γ'), ("delta", 'δ'), ("epsilon", 'ε'), ("varepsilon", 'ε'), ("zeta", 'ζ'), ("eta", 'η'), ("theta", 'θ'), ("vartheta", 'θ'),
    ("iota", 'ι'), ("kappa", 'κ'), ("lambda", 'λ'), ("mu", 'μ'), ("nu", 'ν'), ("xi", 'ξ'), ("pi", 'π'), ("varpi", 'π'), ("rho", 'ρ'), ("varrho", 'ρ'), ("sigma", 'σ'), ("varsigma", 'ς'),
    ("tau", 'τ'), ("upsilon", 'υ'), ("phi", 'φ'), ("varphi", 'φ'), ("chi", 'χ'), ("psi", 'ψ'), ("omega", 'ω'), ("Gamma", 'Γ'), ("Delta", 'Δ'), ("Theta", 'Θ'), ("Lambda", 'Λ'), ("Xi", 'Ξ'),
    ("Pi", 'Π'), ("Sigma", 'Σ'), ("Upsilon", 'Υ'), ("Phi", 'Φ'), ("Psi", 'Ψ'), ("Omega", 'Ω'), ("ell", 'ℓ'), ("hbar", 'ℏ'), ("partial", '∂'), ("nabla", '∇'), ("infty", '∞'), ("aleph", 'ℵ'),
    ("emptyset", '∅'), ("varnothing", '∅'), ("forall", '∀'), ("exists", '∃'), ("nexists", '∄'), ("neg", '¬'), ("lnot", '¬'), ("top", '⊤'), ("bot", '⊥'), ("perp", '⊥'), ("angle", '∠'),
    ("triangle", '△'), ("degree", '°'), ("circ", '∘'), ("bullet", '•'), ("cdot", '·'), ("times", '×'), ("div", '÷'), ("pm", '±'), ("mp", '∓'), ("ast", '*'), ("star", '⋆'), ("oplus", '⊕'),
    ("ominus", '⊖'), ("otimes", '⊗'), ("odot", '⊙'), ("cup", '∪'), ("cap", '∩'), ("sqcup", '⊔'), ("sqcap", '⊓'), ("uplus", '⊎'), ("vee", '∨'), ("lor", '∨'), ("wedge", '∧'), ("land", '∧'),
    ("setminus", '∖'), ("smallsetminus", '∖'), ("backslash", '∖'), ("wr", '≀'), ("amalg", '⨿'), ("dagger", '†'), ("ddagger", '‡'), ("sum", '∑'), ("prod", '∏'), ("coprod", '∐'), ("int", '∫'),
    ("iint", '∬'), ("iiint", '∭'), ("oint", '∮'), ("bigcup", '∪'), ("bigcap", '∩'), ("bigoplus", '⊕'), ("bigotimes", '⊗'), ("bigvee", '∨'), ("bigwedge", '∧'), ("bigsqcup", '⊔'),
    ("leq", '≤'), ("le", '≤'), ("leqslant", '≤'), ("geq", '≥'), ("ge", '≥'), ("geqslant", '≥'), ("neq", '≠'), ("ne", '≠'), ("equiv", '≡'), ("approx", '≈'), ("cong", '≅'), ("sim", '∼'),
    ("simeq", '≃'), ("propto", '∝'), ("ll", '≪'), ("gg", '≫'), ("prec", '≺'), ("succ", '≻'), ("preceq", '⪯'), ("succeq", '⪰'), ("subset", '⊂'), ("supset", '⊃'), ("subseteq", '⊆'),
    ("supseteq", '⊇'), ("subsetneq", '⊊'), ("supsetneq", '⊋'), ("in", '∈'), ("ni", '∋'), ("notin", '∉'), ("vdash", '⊢'), ("dashv", '⊣'), ("models", '⊨'), ("vDash", '⊨'), ("Vdash", '⊩'),
    ("asymp", '≍'), ("doteq", '≐'), ("lhd", '⊲'), ("rhd", '⊳'), ("unlhd", '⊴'), ("unrhd", '⊵'), ("triangleleft", '⊲'), ("triangleright", '⊳'), ("trianglelefteq", '⊴'), ("trianglerighteq", '⊵'),
    ("to", '→'), ("rightarrow", '→'), ("longrightarrow", '→'), ("leftarrow", '←'), ("gets", '←'), ("longleftarrow", '←'), ("leftrightarrow", '↔'), ("longleftrightarrow", '↔'),
    ("Rightarrow", '⇒'), ("Longrightarrow", '⇒'), ("implies", '⇒'), ("Leftarrow", '⇐'), ("impliedby", '⇐'), ("Leftrightarrow", '⇔'), ("Longleftrightarrow", '⇔'), ("iff", '⇔'),
    ("mapsto", '↦'), ("longmapsto", '↦'), ("hookrightarrow", '↪'), ("twoheadrightarrow", '↠'), ("uparrow", '↑'), ("downarrow", '↓'), ("updownarrow", '↕'), ("nearrow", '↗'), ("searrow", '↘'),
    ("rightleftharpoons", '⇌'), ("rightharpoonup", '⇀'), ("ldots", '…'), ("cdots", '…'), ("dots", '…'), ("dotsc", '…'), ("dotsb", '…'), ("vdots", '⋮'), ("ddots", '⋱'), ("prime", '′'),
    ("langle", '⟨'), ("rangle", '⟩'), ("lfloor", '⌊'), ("rfloor", '⌋'), ("lceil", '⌈'), ("rceil", '⌉'), ("lbrace", '{'), ("rbrace", '}'), ("{", '{'), ("}", '}'), ("lbrack", '['), ("rbrack", ']'),
    ("vert", '|'), ("lvert", '|'), ("rvert", '|'), ("mid", '|'), ("Vert", '‖'), ("lVert", '‖'), ("rVert", '‖'), ("|", '‖'), ("parallel", '‖'), ("colon", ':'), ("%", '%'), ("$", '$'), ("#", '#'),
    ("&", '&'), ("_", '_'), ("Re", 'ℜ'), ("Im", 'ℑ'), ("wp", '℘'), ("imath", 'ı'), ("jmath", 'ȷ'), ("square", '□'), ("Box", '□'), ("blacksquare", '■'), ("diamond", '⋄'), ("checkmark", '✓'),
    ("therefore", '∴'), ("because", '∵'), ("lt", '<'), ("gt", '>'), ("cent", '¢'), ("pounds", '£'), ("S", '§'), ("complement", '∁'), ("dotdiv", '∸'), ("dotminus", '∸'), ("slash", '/'), ("surd", '√'),
];

/// Commands that are a word.
const WORDS: &[&str] = &["sin", "cos", "tan", "cot", "sec", "csc", "sinh", "cosh", "tanh", "coth", "arcsin", "arccos", "arctan", "log", "ln", "lg", "exp", "lim", "limsup", "liminf", "max", "min", "sup", "inf", "det", "dim", "gcd", "ker", "deg", "arg", "hom", "Pr", "mod", "bmod"];

/// Commands about looks alone, with nothing after them.
const LOOKS: &[&str] = &[",", ";", ":", "!", ">", " ", "quad", "qquad", "enspace", "thinspace", "displaystyle", "textstyle", "scriptstyle", "limits", "nolimits", "left", "right", "middle", "big", "Big", "bigg", "Bigg", "bigl", "bigr", "Bigl", "Bigr", "biggl", "biggr", "Biggl", "Biggr", "bigm", "Bigm", "hline", "nonumber", "notag", "rm", "bf", "it", "cal", "small", "large", "normalsize", "boldmath", "strut", "allowbreak", "noindent", "centering"];

/// Commands about looks around a group: the group stays.
const FONTS: &[&str] = &["mathbf", "mathrm", "mathit", "mathsf", "mathtt", "mathbb", "mathcal", "mathfrak", "mathscr", "boldsymbol", "bm", "pmb", "mathnormal", "mathop", "mathbin", "mathrel", "mathord", "mathopen", "mathclose", "mathpunct", "displaylines", "smash", "ensuremath", "underline", "boxed", "fbox", "framebox"];

/// Lines and accents over (or braces under) a group, and what each is called here.
const OVERS: &[(&str, &str)] = &[
    ("overline", "overline"), ("bar", "overline"), ("hat", "hat"), ("widehat", "hat"), ("tilde", "tilde"), ("widetilde", "tilde"), ("vec", "vec"), ("overrightarrow", "vec"), ("dot", "dot"), ("ddot", "ddot"), ("check", "check"), ("breve", "breve"), ("acute", "acute"), ("grave", "grave"), ("mathring", "mathring"), ("overbrace", "overbrace"), ("underbrace", "underbrace"), ("cancel", "cancel"), ("bcancel", "cancel"), ("xcancel", "cancel"),
];

/// A sign as it is compared: letters of Unicode's mathematical alphabets as plain ones, and look-alikes as one.
pub fn sign(c: char) -> Option<char> {
    let c = match c {
        '\u{2212}' | '\u{2013}' | '\u{2010}' | '\u{2011}' | '\u{ad}' => '-',
        '\u{22c5}' | '\u{2219}' | '\u{387}' | '\u{2027}' => '·',
        '\u{2223}' | '\u{2758}' => '|',
        '\u{2225}' | '\u{2016}' => '‖',
        '\u{22ef}' => '…',
        '\u{2215}' | '\u{2044}' => '/',
        '\u{2236}' => ':',
        '\u{223c}' | '~' => '∼',
        '\u{2217}' => '*',
        '\u{2206}' | '\u{25b3}' => 'Δ',
        '\u{2126}' => 'Ω',
        '\u{b5}' => 'μ',
        '\u{3f5}' => 'ε',
        '\u{3d5}' => 'φ',
        '\u{3d1}' => 'θ',
        '\u{27f6}' => '→',
        '\u{27f5}' => '←',
        '\u{27f9}' => '⇒',
        '\u{27fa}' => '⇔',
        '\u{2a7d}' => '≤',
        '\u{2a7e}' => '≥',
        '\u{22c3}' => '∪',
        '\u{22c2}' => '∩',
        '\u{2a01}' => '⊕',
        '\u{2a02}' => '⊗',
        '\u{22c0}' => '∧',
        '\u{22c1}' => '∨',
        '\u{2205}' | '\u{2300}' | '\u{f8}' => '∅',
        '\u{2329}' | '\u{3008}' => '⟨',
        '\u{232a}' | '\u{3009}' => '⟩',
        '\u{2019}' | '\'' => '′',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{2113}' => 'ℓ',
        '\u{b0}' | '\u{2218}' => '∘',
        '\u{25a1}' => '□',
        '\u{29f5}' | '\u{2216}' => '∖',
        c if ('\u{1d400}'..='\u{1d7ff}').contains(&c) || "ℂℍℕℙℚℝℤℬℰℱℋℐℒℳℛℊℴℯℭℌℨℜℑ".contains(c) => c.nfkc().next().unwrap_or(c),
        c => c,
    };
    (!c.is_whitespace() && !('\u{200b}'..='\u{200f}').contains(&c)).then(|| match c {
        // Letters of the mathematical alphabets can come out as one of the variants above.
        '\u{3f5}' => 'ε',
        '\u{3d5}' => 'φ',
        '\u{3d1}' => 'θ',
        c => c,
    })
}

struct Reader<'a> {
    s: &'a [char],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.at).copied()
    }
    fn spaces(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace() || c == '~') {
            self.at += 1;
        }
    }
    /// The name after a backslash.
    fn name(&mut self) -> String {
        let from = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.at += 1;
        }
        if self.at == from {
            self.at = (self.at + 1).min(self.s.len());
        }
        self.s[from..self.at].iter().collect()
    }
    /// What is between two braces, as written. The opening one is next.
    fn raw(&mut self) -> String {
        self.spaces();
        if self.peek() != Some('{') {
            return String::new();
        }
        let from = self.at + 1;
        let mut deep = 0;
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                '\\' => self.at += 1,
                '{' => deep += 1,
                '}' => {
                    deep -= 1;
                    if deep == 0 {
                        return self.s[from..self.at - 1].iter().collect();
                    }
                }
                _ => {}
            }
        }
        self.at = self.s.len();
        self.s[from.min(self.at)..].iter().collect()
    }
    /// A group in braces, or the one thing that follows.
    fn group(&mut self) -> Vec<Node> {
        self.spaces();
        if self.peek() == Some('{') {
            self.at += 1;
            let v = self.nodes(&|r| r.peek() == Some('}'));
            self.at = (self.at + 1).min(self.s.len());
            return v;
        }
        let mut v = Vec::new();
        self.one(&mut v);
        v
    }
    fn nodes(&mut self, end: &dyn Fn(&Self) -> bool) -> Vec<Node> {
        let mut v = Vec::new();
        while self.at < self.s.len() && !end(self) {
            self.one(&mut v);
        }
        v
    }
    fn starts(&self, t: &str) -> bool {
        t.chars().enumerate().all(|(k, c)| self.s.get(self.at + k) == Some(&c))
    }
    fn grid(&mut self, env: &str) -> Vec<Node> {
        if matches!(env, "array" | "tabular" | "alignedat" | "alignat") {
            self.raw();
        }
        let stop = format!("\\end{{{env}}}");
        let mut rows: Vec<Vec<Vec<Node>>> = vec![vec![]];
        while self.at < self.s.len() {
            let cell = self.nodes(&|r: &Self| r.peek() == Some('&') || r.starts("\\\\") || r.starts("\\cr") || r.starts("\\end"));
            rows.last_mut().expect("one row").push(cell);
            if self.starts("\\\\") || self.starts("\\cr") {
                self.at += if self.starts("\\\\") { 2 } else { 3 };
                // \\[2pt]
                self.spaces();
                if self.peek() == Some('[') {
                    let close = self.s[self.at..].iter().take(12).position(|c| *c == ']');
                    if let Some(n) = close.filter(|n| self.s[self.at + 1..self.at + n].iter().collect::<String>().trim_end().ends_with(|c: char| c.is_ascii_alphabetic()) && self.s[self.at + 1..self.at + n].iter().any(char::is_ascii_digit)) {
                        self.at += n + 1;
                    }
                }
                rows.push(vec![]);
            } else if self.peek() == Some('&') {
                self.at += 1;
            } else {
                break;
            }
        }
        if self.starts(&stop) {
            self.at += stop.chars().count();
        } else if self.starts("\\end") {
            self.at += 4;
            self.raw();
        }
        rows.retain(|r| r.iter().any(|c| !c.is_empty()));
        let steps = matches!(env, "aligned" | "align" | "align*" | "split" | "gathered" | "gather" | "gather*" | "alignedat" | "equation" | "equation*" | "eqnarray" | "eqnarray*" | "multline");
        if steps {
            // Steps under each other: only the rows mean something.
            rows = rows.into_iter().map(|r| vec![r.into_iter().flatten().collect()]).collect();
            if rows.len() == 1 {
                return rows.remove(0).remove(0);
            }
        }
        let g = Grid(rows);
        match env {
            "pmatrix" => vec![Sign('('), g, Sign(')')],
            "bmatrix" => vec![Sign('['), g, Sign(']')],
            "Bmatrix" => vec![Sign('{'), g, Sign('}')],
            "vmatrix" => vec![Sign('|'), g, Sign('|')],
            "Vmatrix" => vec![Sign('‖'), g, Sign('‖')],
            "cases" => vec![Sign('{'), g],
            _ => vec![g],
        }
    }
    fn script(&mut self, up: bool, out: &mut Vec<Node>) {
        let mut g = self.group();
        // f^{\prime}, and a script wrapped in an empty base.
        if up && !g.is_empty() && g.iter().all(|n| *n == Sign('′')) {
            out.append(&mut g);
            return;
        }
        match out.last_mut() {
            Some(Script(a, b)) if (if up { b.is_empty() } else { a.is_empty() }) => *(if up { b } else { a }) = g,
            _ => out.push(if up { Script(vec![], g) } else { Script(g, vec![]) }),
        }
    }
    fn one(&mut self, out: &mut Vec<Node>) {
        let Some(c) = self.peek() else { return };
        self.at += 1;
        match c {
            '$' | '}' | '&' => {}
            '{' => {
                let v = self.nodes(&|r| r.peek() == Some('}'));
                self.at = (self.at + 1).min(self.s.len());
                out.extend(v);
            }
            '^' | '_' => self.script(c == '^', out),
            '\\' => self.command(out),
            c => {
                if let Some(c) = sign(c).filter(|_| c != '~') {
                    out.push(Sign(c));
                }
            }
        }
        // ". . ." is an ellipsis.
        if out.len() >= 3 && out[out.len() - 3..].iter().all(|n| matches!(n, Sign('.' | '·'))) {
            out.truncate(out.len() - 3);
            out.push(Sign('…'));
        }
    }
    fn command(&mut self, out: &mut Vec<Node>) {
        let n = self.name();
        if let Some((_, c)) = SIGNS.iter().find(|(k, _)| *k == n) {
            return out.push(Sign(sign(*c).unwrap_or(*c)));
        }
        if WORDS.contains(&n.as_str()) {
            return out.push(Word(if n == "bmod" { "mod".into() } else { n }));
        }
        if let Some((_, k)) = OVERS.iter().find(|(k, _)| *k == n) {
            let g = self.group();
            return out.push(Over(k, g));
        }
        if FONTS.contains(&n.as_str()) {
            let g = self.group();
            return out.extend(g);
        }
        match n.as_str() {
            "left" | "right" => {
                // \left. and \right. draw nothing.
                self.spaces();
                if self.peek() == Some('.') {
                    self.at += 1;
                }
            }
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let (a, b) = (self.group(), self.group());
                out.push(Frac(a, b));
            }
            "binom" | "dbinom" | "tbinom" => {
                let (a, b) = (self.group(), self.group());
                out.extend([Sign('('), Grid(vec![vec![a], vec![b]]), Sign(')')]);
            }
            "sqrt" => {
                self.spaces();
                let mut of = Vec::new();
                if self.peek() == Some('[') {
                    self.at += 1;
                    of = self.nodes(&|r| r.peek() == Some(']'));
                    self.at = (self.at + 1).min(self.s.len());
                }
                let g = self.group();
                out.push(Root(of, g));
            }
            "text" | "textrm" | "textbf" | "textit" | "textsf" | "texttt" | "mbox" | "hbox" | "operatorname" | "operatorname*" | "textnormal" | "mathrm*" => {
                if self.peek() == Some('*') {
                    self.at += 1;
                }
                let t = self.raw();
                if t.contains(['\\', '$', '^', '_']) {
                    out.extend(parse(&t));
                } else {
                    for w in t.split_whitespace() {
                        let w: String = w.chars().filter_map(sign).collect();
                        if w.chars().count() > 1 && w.chars().all(char::is_alphabetic) {
                            out.push(Word(w));
                        } else {
                            out.extend(w.chars().map(Sign));
                        }
                    }
                }
            }
            "begin" => {
                let env = self.raw();
                let g = self.grid(&env);
                out.extend(g);
            }
            "end" => {
                self.raw();
            }
            "tag" | "label" | "hspace" | "vspace" | "phantom" | "hphantom" | "vphantom" | "color" | "textcolor" | "mspace" => {
                if self.peek() == Some('*') {
                    self.at += 1;
                }
                self.raw();
            }
            "substack" => {
                self.spaces();
                let t = self.raw();
                out.extend(parse(&format!("\\begin{{gathered}}{t}\\end{{gathered}}")));
            }
            "stackrel" | "overset" => {
                let (a, b) = (self.group(), self.group());
                out.extend(b);
                out.push(Script(vec![], a));
            }
            "underset" => {
                let (a, b) = (self.group(), self.group());
                out.extend(b);
                out.push(Script(a, vec![]));
            }
            "xrightarrow" | "xleftarrow" | "xmapsto" => {
                self.spaces();
                let mut under = Vec::new();
                if self.peek() == Some('[') {
                    self.at += 1;
                    under = self.nodes(&|r| r.peek() == Some(']'));
                    self.at = (self.at + 1).min(self.s.len());
                }
                let over = self.group();
                out.push(Sign(match n.as_str() {
                    "xrightarrow" => '→',
                    "xmapsto" => '↦',
                    _ => '←',
                }));
                out.push(Script(under, over));
            }
            "pmod" => {
                let g = self.group();
                out.extend([Sign('('), Word("mod".into())]);
                out.extend(g);
                out.push(Sign(')'));
            }
            "not" => {
                let g = self.group();
                match g.first() {
                    Some(Sign(c)) => {
                        let one: String = [*c, '\u{338}'].into_iter().nfc().collect();
                        let mut cs = one.chars();
                        match (cs.next(), cs.next()) {
                            (Some(c), None) => out.push(Sign(c)),
                            _ => out.push(Unknown("not".into())),
                        }
                    }
                    _ => out.push(Unknown("not".into())),
                }
            }
            "\\" | "newline" => {}
            _ if LOOKS.contains(&n.as_str()) => {}
            _ => out.push(Unknown(n)),
        }
    }
}

/// A reader's LaTeX taken apart. Dollar signs and \[ \] around it are dropped.
pub fn parse(t: &str) -> Vec<Node> {
    let t = t.trim().trim_start_matches("\\[").trim_end_matches("\\]").trim_start_matches("\\(").trim_end_matches("\\)");
    let s: Vec<char> = t.chars().collect();
    let v = Reader { s: &s, at: 0 }.nodes(&|_| false);
    tidy(v)
}

/// The same thing said one way: a grid of one cell is what is in it, an empty script is nothing.
fn tidy(v: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::with_capacity(v.len());
    for n in v {
        match n {
            Frac(a, b) => out.push(Frac(tidy(a), tidy(b))),
            Root(a, b) => out.push(Root(tidy(a), tidy(b))),
            Over(k, a) => {
                let a = tidy(a);
                if !a.is_empty() {
                    out.push(Over(k, a));
                }
            }
            Script(a, b) => {
                let (a, b) = (tidy(a), tidy(b));
                // A degree sign is written as a power of a small ring.
                if !(a.is_empty() && b.is_empty()) {
                    out.push(Script(a, b));
                }
            }
            Grid(rows) => {
                let mut rows: Vec<Vec<Vec<Node>>> = rows.into_iter().map(|r| r.into_iter().map(tidy).collect()).collect();
                // Steps lined up at their equals signs: the columns are looks, not a matrix's.
                let bracket = matches!(out.last(), Some(Sign('(' | '[' | '|' | '‖')));
                while !bracket && !rows.is_empty() && rows.iter().all(|r| r.len() > 1 && r[0].is_empty()) {
                    rows.iter_mut().for_each(|r| drop(r.remove(0)));
                }
                let lined = |r: &Vec<Vec<Node>>| r.len() < 2 || matches!(r[1].first(), Some(Sign('=' | '≠' | '<' | '>' | '≤' | '≥' | '≈' | '≡' | '≅' | '∼' | '→' | '⇒' | '⇔' | '⊂' | '⊆' | '∈')));
                if !bracket && rows.iter().any(|r| r.len() > 1) && rows.iter().all(lined) {
                    rows = rows.into_iter().map(|r| vec![r.into_iter().flatten().collect()]).collect();
                }
                if rows.len() == 1 && rows[0].len() == 1 {
                    out.extend(rows.remove(0).remove(0));
                } else if !rows.is_empty() {
                    out.push(Grid(rows));
                }
            }
            n => out.push(n),
        }
    }
    out
}

/// What two readings are compared by. Words and loose letters count as the same ("sin" and \sin).
pub fn same(v: &[Node]) -> String {
    let mut s = String::new();
    for n in v {
        match n {
            Sign(c) => s.push(*c),
            Word(w) => s.push_str(w),
            Frac(a, b) => s.push_str(&format!("\\f{{{}}}{{{}}}", same(a), same(b))),
            Root(a, b) => s.push_str(&format!("\\r{{{}}}{{{}}}", same(a), same(b))),
            Script(a, b) => {
                if !a.is_empty() {
                    s.push_str(&format!("_{{{}}}", same(a)));
                }
                if !b.is_empty() {
                    s.push_str(&format!("^{{{}}}", same(b)));
                }
            }
            Over(k, a) => s.push_str(&format!("\\{k}{{{}}}", same(a))),
            Grid(rows) => {
                s.push_str("\\g{");
                // Empty cells at a row's end are how a reader pads it; the ones before say where the rest stands.
                for r in rows {
                    let n = r.iter().rposition(|c| !c.is_empty()).map_or(0, |k| k + 1);
                    s.push_str(&r[..n].iter().map(|c| same(c)).collect::<Vec<_>>().join("&"));
                    s.push_str("\\\\");
                }
                s.push('}');
            }
            Unknown(n) => s.push_str(&format!("\\?{n} ")),
        }
    }
    s
}

pub fn has_unknown(v: &[Node]) -> bool {
    v.iter().any(|n| match n {
        Unknown(_) => true,
        Frac(a, b) | Root(a, b) | Script(a, b) => has_unknown(a) || has_unknown(b),
        Over(_, a) => has_unknown(a),
        Grid(r) => r.iter().flatten().any(|c| has_unknown(c)),
        _ => false,
    })
}

/// Every sign in it, one by one, with a blank wherever a number ends (a script, a cell, a fraction's part).
pub fn signs(v: &[Node], out: &mut Vec<char>) {
    let part = |a: &[Node], out: &mut Vec<char>| {
        out.push(' ');
        signs(a, out);
        out.push(' ');
    };
    for n in v {
        match n {
            Sign(c) => out.push(*c),
            Word(w) => out.extend(w.chars()),
            Frac(a, b) | Script(a, b) => {
                part(a, out);
                part(b, out);
            }
            Root(a, b) => {
                out.push('√');
                part(a, out);
                part(b, out);
            }
            Over(_, a) => part(a, out),
            Grid(r) => r.iter().flatten().for_each(|c| part(c, out)),
            Unknown(n) => out.extend(n.chars()),
        }
    }
}

/// Written out again, plainly: what Lightwell stores.
pub fn write(v: &[Node]) -> String {
    let mut s = String::new();
    let between = "=≠<>≤≥≈≡≅∼≃∝→←↔⇒⇐⇔↦∈∉⊂⊆⊃⊇⊢⊨∧∨∪∩+±×÷∓⊕⊗∖";
    for (k, n) in v.iter().enumerate() {
        match n {
            Sign('{') => s.push_str("\\{"),
            Sign('}') => s.push_str("\\}"),
            Sign(c) if between.contains(*c) || (*c == '-' && k > 0 && !matches!(v[k - 1], Sign(p) if "([{,=<>≤≥+-·×÷|→⇒".contains(p))) => {
                if !s.is_empty() && !s.ends_with(' ') {
                    s.push(' ');
                }
                s.push(*c);
                s.push(' ');
            }
            Sign(',') => s.push_str(", "),
            Sign('′') => s.push('\''),
            Sign(c) => s.push(*c),
            Word(w) => {
                if s.ends_with(|c: char| c.is_alphanumeric() || c == '}' || c == ')') {
                    s.push(' ');
                }
                s.push_str(w);
                if matches!(v.get(k + 1), Some(Sign(c)) if c.is_alphanumeric() || *c == '-') || matches!(v.get(k + 1), Some(Word(_) | Frac(..) | Root(..) | Over(..))) {
                    s.push(' ');
                }
            }
            Frac(a, b) => s.push_str(&format!("\\frac{{{}}}{{{}}}", write(a), write(b))),
            Root(a, b) if a.is_empty() => s.push_str(&format!("\\sqrt{{{}}}", write(b))),
            Root(a, b) => s.push_str(&format!("\\sqrt[{}]{{{}}}", write(a), write(b))),
            Script(a, b) => {
                for (m, x) in [('_', a), ('^', b)] {
                    if !x.is_empty() {
                        let t = write(x);
                        s.push_str(&if t.chars().count() == 1 && m == '_' { format!("_{t}") } else { format!("{m}{{{t}}}") });
                    }
                }
            }
            Over(k, a) => s.push_str(&format!("\\{k}{{{}}}", write(a))),
            Grid(rows) => {
                let body: Vec<String> = rows.iter().map(|r| r.iter().map(|c| write(c)).collect::<Vec<_>>().join(" & ")).collect();
                s.push_str(&format!("\\begin{{matrix}} {} \\end{{matrix}}", body.join(" \\\\ ")));
            }
            Unknown(n) => s.push_str(&format!("\\{n} ")),
        }
    }
    s.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eq(a: &str, b: &str) -> bool {
        same(&parse(a)) == same(&parse(b))
    }

    #[test]
    fn looks_do_not_count_and_places_do() {
        assert!(eq("\\frac {1 0}{9} ^ {2}", "$\\dfrac{10}{9}^2$"));
        assert!(eq("\\left( \\begin{array}{cc} 1 & 0 \\\\ 0 & 1 \\end{array} \\right)", "\\begin{pmatrix}1&0\\\\0&1\\\\\\end{pmatrix}"));
        assert!(eq("x_i^2", "x^{2}_{i}"));
        assert!(eq("\\sin \\theta \\cdot \\mathbf{v}", "\\operatorname{sin}\\theta\\cdot v"));
        assert!(eq("a_1, \\ldots, a_n", "a_{1},. . .,a_{n}"));
        assert!(eq("A \\not= B", "A\\neq B"));
        assert!(!eq("x^2", "x2") && !eq("x_2", "x^2") && !eq("\\bar{x}", "x") && !eq("\\frac{a}{b}c", "\\frac{ac}{b}"));
        assert!(!eq("\\begin{matrix}1&&2\\end{matrix}", "\\begin{matrix}1&2\\end{matrix}"));
        assert!(!eq("\\|x\\|", "|x|"));
        assert!(eq("\\begin{aligned} && = b \\\\ && + c \\end{aligned}", "\\begin{array}{l} = b \\\\ + c \\end{array}"));
        assert!(eq("\\begin{array}{rcl} a &=& b \\\\ &=& c \\end{array}", "\\begin{aligned} a &= b \\\\ &= c \\end{aligned}"));
    }

    #[test]
    fn it_is_written_one_way() {
        assert_eq!(write(&parse("\\sum _ { k = 1 } ^ { n } k = \\frac { n ( n + 1 ) } { 2 }")), "∑_{k = 1}^{n}k = \\frac{n(n + 1)}{2}");
        assert_eq!(write(&parse("\\begin{bmatrix} 1 & -2 \\\\ 0 & 1 0 \\end{bmatrix}")), "[\\begin{matrix} 1 & -2 \\\\ 0 & 10 \\end{matrix}]");
        assert_eq!(write(&parse("\\{ x \\in \\mathbb{R} \\}")), "\\{x ∈ R\\}");
        assert!(has_unknown(&parse("\\sqrt{\\foo{a}}")));
    }

    #[test]
    fn broken_latex_ends() {
        for t in ["\\frac{1", "\\begin{array}{c", "{{{", "x^", "\\", "\\sqrt[", "\\begin{array}{cc} 1 & 2 \\\\", "\\end{array}", "\\left", "}}", "\\begin"] {
            let _ = write(&parse(t));
        }
    }
}
