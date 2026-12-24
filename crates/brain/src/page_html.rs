//! Web pages, EPUB pages and OpenStax's CNXML as plain text for the knowledge library, with what the page says kept
//! whole: equations as LaTeX between $ signs (from the page's own LaTeX copy when it has one, else read out of its
//! MathML, mathml.rs), powers and indexes as ^ and _, code with its lines, tables as rows of cells. Before this (Dec
//! 2026) 6.626 x 10^-34 read as 10-34 and a 3 by 3 matrix as nine digits in a row, and facts were written from that.
//!
//! The text is a small Markdown: "#" headings, blank lines between paragraphs, ``` around code, $$ around an equation
//! on lines of its own, "| a | b |" table rows. page_pieces.rs cuts it without ever cutting inside one of those.

use crate::mathml;

/// One start or end tag, or the text between two.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Open { name: String, attrs: Vec<(String, String)>, empty: bool },
    Close(String),
    Text(String),
}

/// A tag's name without its namespace ("m:math" is "math").
fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

/// The page as tags and text, in order. Comments, the doctype and processing instructions are left out; a "<" that
/// starts no tag is text; the inside of script, style and noscript is one piece of text.
pub fn tokens(html: &str) -> Vec<Token> {
    let b = html.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut from = 0;
    let text = |out: &mut Vec<Token>, a: usize, z: usize| {
        if z > a {
            out.push(Token::Text(html[a..z].to_string()));
        }
    };
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            text(&mut out, from, i);
            i = rest.find("-->").map(|p| i + p + 3).unwrap_or(b.len());
            from = i;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            text(&mut out, from, i);
            let end = rest.find("]]>").map(|p| i + p).unwrap_or(b.len());
            // Its inside is plain characters: written as entities so it reads back as it stands.
            out.push(Token::Text(html[(i + 9).min(end)..end].replace('&', "&amp;")));
            i = (end + 3).min(b.len());
            from = i;
            continue;
        }
        let c = b.get(i + 1).copied().unwrap_or(0);
        if !(c.is_ascii_alphabetic() || c == b'/' || c == b'!' || c == b'?') {
            i += 1;
            continue;
        }
        // The end of the tag: a ">" outside quotes.
        let mut j = i + 1;
        let mut quote = 0u8;
        while j < b.len() && (quote != 0 || b[j] != b'>') {
            if quote != 0 {
                if b[j] == quote {
                    quote = 0;
                }
            } else if (b[j] == b'"' || b[j] == b'\'') && b[j - 1] == b'=' {
                quote = b[j];
            }
            j += 1;
        }
        text(&mut out, from, i);
        if j >= b.len() {
            return out;
        }
        let inside = &html[i + 1..j];
        i = j + 1;
        from = i;
        if c == b'!' || c == b'?' {
            continue;
        }
        if let Some(name) = inside.strip_prefix('/') {
            out.push(Token::Close(local(name.trim())));
            continue;
        }
        let empty = inside.ends_with('/');
        let inside = inside.trim_end_matches('/');
        let cut = inside.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inside.len());
        let name = local(&inside[..cut]);
        let attrs = attributes(&inside[cut..]);
        if ["script", "style", "noscript"].contains(&name.as_str()) && !empty {
            let close = format!("</{name}");
            let end = find_ci(&html[i..], &close).map(|p| i + p).unwrap_or(b.len());
            out.push(Token::Open { name: name.clone(), attrs, empty: false });
            text(&mut out, i, end);
            out.push(Token::Close(name));
            i = html[end..].find('>').map(|p| end + p + 1).unwrap_or(b.len());
            from = i;
            continue;
        }
        out.push(Token::Open { name, attrs, empty });
    }
    text(&mut out, from, b.len());
    out
}

/// Where `needle` (lower case, ASCII) starts in `hay`, whatever its case.
pub(crate) fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.as_bytes().windows(needle.len()).position(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        let cut = rest.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(rest.len());
        let name = rest[..cut].to_ascii_lowercase();
        rest = rest[cut..].trim_start();
        let mut value = String::new();
        if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            let (v, after) = match r.chars().next() {
                Some(q @ ('"' | '\'')) => r[1..].split_once(q).unwrap_or((&r[1..], "")),
                _ => r.split_at(r.find(char::is_whitespace).unwrap_or(r.len())),
            };
            value = entities(v);
            rest = after.trim_start();
        }
        if !name.is_empty() {
            out.push((name, value));
        } else if cut == 0 && !rest.is_empty() && value.is_empty() {
            // A stray character: step over it.
            rest = &rest[rest.chars().next().map_or(1, char::len_utf8)..];
        }
    }
    out
}

pub fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> &'a str {
    attrs.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v.as_str())
}

/// Where the element opened at `at` ends: the index just past its closing tag.
pub fn end_of(t: &[Token], at: usize) -> usize {
    let Token::Open { name, empty, .. } = &t[at] else { return at + 1 };
    if *empty {
        return at + 1;
    }
    let mut depth = 0;
    for (i, x) in t.iter().enumerate().skip(at) {
        match x {
            Token::Open { name: n, empty: false, .. } if n == name => depth += 1,
            Token::Close(n) if n == name => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    t.len()
}

/// Tags with no inside, which HTML writes without a closing slash.
const VOID: &[&str] = &["br", "img", "hr", "input", "meta", "link", "wbr", "col", "source", "track", "area", "base", "embed", "newline"];
/// Tags that start and end a paragraph.
const BLOCK: &[&str] = &["p", "div", "section", "article", "main", "header", "footer", "aside", "li", "ul", "ol", "dl", "para", "note", "example", "exercise", "problem", "solution", "list", "item", "figure", "figcaption", "blockquote", "dd", "dt", "caption", "h5", "h6", "equation", "address", "details", "summary", "hr", "center"];

/// The LaTeX of an equation as this library writes it: outer style wrappers off, one line.
fn tidy_tex(s: &str) -> String {
    // A "%" hides the rest of its line in LaTeX. Lines are joined here, so comments go first; on a last line (or where
    // the page joined the lines already) only the mark itself goes.
    let mut t = String::new();
    let mut lines = s.trim().lines().peekable();
    while let Some(l) = lines.next() {
        let kept = crate::page_pieces::uncommented(l);
        t.push_str(kept);
        if lines.peek().is_none() {
            let mut rest = &l[kept.len()..];
            while let Some(r) = rest.strip_prefix('%') {
                let k = crate::page_pieces::uncommented(r);
                t.push_str(k);
                rest = &r[k.len()..];
            }
        }
        t.push(' ');
    }
    let mut t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    loop {
        let mut u = t.trim();
        if let Some(r) = u.strip_prefix('{').and_then(|r| r.strip_suffix('}')).filter(|r| balanced(r) && r.trim_start().starts_with("\\displaystyle")) {
            u = r.trim();
        }
        u = u.strip_prefix("\\displaystyle").or_else(|| u.strip_prefix("\\textstyle")).filter(|r| !r.starts_with(|c: char| c.is_alphabetic())).unwrap_or(u).trim();
        for (a, z) in [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$")] {
            if let Some(r) = u.strip_prefix(a).and_then(|r| r.strip_suffix(z)) {
                u = r.trim();
                break;
            }
        }
        if u == t {
            return t;
        }
        t = u.to_string();
    }
}

fn balanced(s: &str) -> bool {
    let mut d = 0i32;
    let mut esc = false;
    for c in s.chars() {
        match c {
            _ if esc => esc = false,
            '\\' => esc = true,
            '{' => d += 1,
            '}' => {
                d -= 1;
                if d < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    d == 0
}

/// A <math> element's LaTeX, and whether it stands on a line of its own.
fn math_of(t: &[Token]) -> (String, bool) {
    let Some(Token::Open { attrs, .. }) = t.first() else { return (String::new(), false) };
    let display = attr(attrs, "display") == "block" || attr(attrs, "mode") == "display";
    // The page's own LaTeX: an annotation (Wikipedia, KaTeX, pandoc), else alttext (arXiv's pages).
    for (i, x) in t.iter().enumerate() {
        if let Token::Open { name, attrs, .. } = x {
            if name == "annotation" && attr(attrs, "encoding").to_ascii_lowercase().contains("tex") {
                let s: String = t[i + 1..].iter().map_while(|x| if let Token::Text(s) = x { Some(entities(s)) } else { None }).collect();
                if !s.trim().is_empty() {
                    return (tidy_tex(&s), display);
                }
            }
        }
    }
    // Wikipedia's own pages carry the LaTeX as it was typed beside the MathML.
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(attr(attrs, "data-mw")) {
        if let Some(s) = v["body"]["extsrc"].as_str().filter(|s| !s.trim().is_empty()) {
            return (tidy_tex(s), display);
        }
    }
    let alt = attr(attrs, "alttext");
    if !alt.trim().is_empty() && (alt.contains('\\') || alt.contains('^') || alt.contains('_') || alt.chars().count() < 4) {
        return (tidy_tex(alt), display);
    }
    (mathml::latex(t), display)
}

struct Table {
    rows: Vec<Vec<String>>,
    /// Cells a row above still fills (rowspan): (column, rows left, text).
    down: Vec<(usize, usize, String)>,
    caption: String,
    /// arXiv's pages set numbered equations as a table: an equation's parts, then its number.
    equation: bool,
}

/// A cell this long, or one holding a table, is written once however many columns and rows it spans.
const SHORT_CELL: usize = 200;
/// The places one page's cells may span, and the blank ones its uneven rows are filled up with. Past them a cell spans
/// nothing and rows stay uneven: the words are kept, only their columns shift.
const SPANNED: usize = 20_000;
const FILLED: usize = 200_000;
/// The most text one page gives, counted at each table it passes through: this much and so many times its length.
const WRITTEN: usize = 4 << 20;
const TIMES: usize = 40;

struct Reader {
    /// The text being written: the page's own at the bottom, a cell's, heading's or index's on top.
    out: Vec<String>,
    tables: Vec<Table>,
    /// The cells open now: (table depth, colspan, rowspan).
    cells: Vec<(usize, usize, usize)>,
    last_math: String,
    /// What is left of the page's limits: spanned places, blank ones, bytes.
    left: (usize, usize, usize),
}

impl Reader {
    fn new(cells: Vec<(usize, usize, usize)>, left: (usize, usize, usize)) -> Reader {
        Reader { out: vec![String::new()], tables: Vec::new(), cells, last_math: String::new(), left }
    }
    /// The words of a heading, caption or index, read on their own but within the page's limits.
    fn inside(&mut self, t: &[Token]) -> String {
        let mut sub = Reader::new(vec![(0, 0, 0)], self.left);
        walk(&mut sub, t);
        self.left = sub.left;
        sub.out.concat()
    }
    fn push(&mut self, s: &str) {
        let Some(left) = self.left.2.checked_sub(s.len()) else {
            self.left.2 = 0;
            return;
        };
        self.left.2 = left;
        self.out.last_mut().expect("the page's own text").push_str(s);
    }
    fn gap(&mut self) {
        let o = self.out.last_mut().expect("the page's own text");
        while o.ends_with([' ', '\t']) {
            o.pop();
        }
        if !o.is_empty() && !o.ends_with("\n\n") {
            o.push_str(if o.ends_with('\n') { "\n" } else { "\n\n" });
        }
    }
    fn math(&mut self, tex: &str, display: bool) {
        if tex.is_empty() {
            return;
        }
        if display && self.cells.is_empty() {
            self.gap();
            self.push(&format!("$$\n{tex}\n$$\n\n"));
        } else {
            self.push(&format!("${tex}$"));
        }
        self.last_math = tex.to_string();
    }
    fn end_cell(&mut self) {
        let Some((depth, cols, rows)) = self.cells.pop() else { return };
        let text = self.out.pop().unwrap_or_default();
        let Some(t) = self.tables.get_mut(depth - 1) else { return };
        if t.rows.is_empty() {
            t.rows.push(Vec::new());
        }
        let row = t.rows.last_mut().expect("a row");
        fill_down(row, &mut t.down);
        // A short cell is said in each place it spans, so that each row reads on its own. A long one, or one
        // holding a table, is said once: search finds it there, and a copy adds nothing (asked for by the Models project).
        let (cols, rows) = match self.left.0.checked_sub(cols * rows - 1) {
            Some(left) => {
                self.left.0 = left;
                (cols, rows)
            }
            None => (1, 1),
        };
        let again = if text.len() > SHORT_CELL || text.contains("|---|") { String::new() } else { text.clone() };
        let mut first = Some(text);
        for _ in 0..cols {
            if rows > 1 {
                t.down.push((row.len(), rows - 1, again.clone()));
            }
            row.push(first.take().unwrap_or_else(|| again.clone()));
        }
    }
    fn new_row(&mut self) {
        let depth = self.tables.len();
        while self.cells.last().is_some_and(|c| c.0 == depth) {
            self.end_cell();
        }
        let Some(t) = self.tables.last_mut() else { return };
        if t.rows.last().is_some_and(|r| r.is_empty()) {
            return;
        }
        if let Some(r) = t.rows.last_mut() {
            fill_down(r, &mut t.down);
        }
        t.down.retain(|d| d.1 > 0);
        t.rows.push(Vec::new());
    }
    fn end_table(&mut self) {
        self.new_row();
        let Some(mut t) = self.tables.pop() else { return };
        t.rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
        self.gap();
        if !t.caption.trim().is_empty() {
            self.push(&format!("{}\n\n", one_line(&t.caption)));
        }
        if t.equation {
            let mut lines = Vec::new();
            let mut words = Vec::new();
            for row in &t.rows {
                let mut line = Vec::new();
                for c in row.iter().map(|c| one_line(c)).filter(|c| !c.is_empty()) {
                    // A cell is one equation, or its number and words around it.
                    match c.strip_prefix('$').and_then(|c| c.strip_suffix('$')).filter(|c| !c.contains('$')) {
                        Some(m) => line.push(m.to_string()),
                        None => words.push(c),
                    }
                }
                if !line.is_empty() {
                    lines.push(line.join(" "));
                }
            }
            match lines.len() {
                0 => {}
                1 => self.push(&format!("$$\n{}\n$$\n", lines[0])),
                _ => self.push(&format!("$$\n\\begin{{gathered}} {} \\end{{gathered}}\n$$\n", lines.join(" \\\\ "))),
            }
            self.push(&words.join(" "));
            self.gap();
            return;
        }
        let wide = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        // A table used to lay a page out (one column, or cells holding whole blocks) is its cells, one after another.
        let layout = wide < 2 || t.rows.iter().flatten().any(|c| c.contains("```") || c.contains("\n| ") && c.chars().count() > 300 || c.contains("\n# ") || c.chars().count() > 700);
        if layout {
            for c in t.rows.iter().flatten().filter(|c| !c.trim().is_empty()) {
                self.push(c.trim());
                self.gap();
            }
            return;
        }
        let blank: usize = t.rows.iter().map(|r| wide - r.len()).sum();
        let even = self.left.1.checked_sub(blank).inspect(|left| self.left.1 = *left).is_some();
        for (i, r) in t.rows.iter().enumerate() {
            let mut r: Vec<String> = r.iter().map(|c| cell(c)).collect();
            // One cell across the whole table is a title in it: said once.
            if i > 0 && r.len() == wide && r.iter().all(|c| *c == r[0]) {
                r[1..].iter_mut().for_each(String::clear);
            }
            if even {
                r.resize(wide, String::new());
            }
            self.push(&format!("| {} |\n", r.join(" | ")));
            if i == 0 {
                self.push(&format!("|{}\n", "---|".repeat(wide)));
            }
        }
        self.gap();
    }
}

/// Puts the cells that rows above still fill where this row has got to.
fn fill_down(row: &mut Vec<String>, down: &mut [(usize, usize, String)]) {
    while let Some(d) = down.iter_mut().find(|d| d.1 > 0 && d.0 == row.len()) {
        d.1 -= 1;
        row.push(d.2.clone());
    }
}

/// A cell on one line; a table inside it becomes its cells, set apart by ";".
fn cell(s: &str) -> String {
    let inner = |l: &str| l.trim().strip_prefix("| ").and_then(|l| l.strip_suffix(" |")).map(|l| l.split(" | ").map(str::trim).filter(|c| !c.is_empty()).collect::<Vec<_>>().join("; "));
    let lines: Vec<String> = s.lines().filter(|l| !l.trim().starts_with("|---|")).map(|l| inner(l).unwrap_or_else(|| l.to_string())).collect();
    one_line(&lines.join("\n"))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

const ELEMENTS: &str = " H He Li Be B C N O F Ne Na Mg Al Si P S Cl Ar K Ca Sc Ti V Cr Mn Fe Co Ni Cu Zn Ga Ge As Se Br Kr Rb Sr Y Zr Nb Mo Tc Ru Rh Pd Ag Cd In Sn Sb Te I Xe Cs Ba La Ce Pr Nd Pm Sm Eu Gd Tb Dy Ho Er Tm Yb Lu Hf Ta W Re Os Ir Pt Au Hg Tl Pb Bi Po At Rn Fr Ra Ac Th Pa U Np Pu ";

/// Whether what a small number hangs on is a chemical formula ("H", "CaSO", "Ca(OH)"): then H2O is written as
/// chemists type it, which is also what people search for. W_1 and f(x)_2 are maths and keep their index. One symbol
/// alone counts only for the elements that come as molecules (H2, O3, S8).
fn chemical(before: &str) -> bool {
    let mut c: Vec<char> = before.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '(' | ')')).collect();
    c.reverse();
    // "(H2O": a bracket opened before the formula isn't part of it.
    while c.first() == Some(&'(') && c.iter().filter(|x| **x == '(').count() > c.iter().filter(|x| **x == ')').count() {
        c.remove(0);
    }
    let (mut i, mut depth, mut symbols) = (0, 0i32, 0);
    while i < c.len() {
        match c[i] {
            '(' => depth += 1,
            ')' if depth > 0 && c[i - 1] != '(' => depth -= 1,
            x if x.is_ascii_digit() => {}
            x if x.is_ascii_uppercase() => {
                symbols += 1;
                match c.get(i + 1).filter(|n| n.is_ascii_lowercase()) {
                    Some(n) if ELEMENTS.contains(&format!(" {x}{n} ")) => i += 1,
                    None if ELEMENTS.contains(&format!(" {x} ")) => {}
                    _ => return false,
                }
            }
            _ => return false,
        }
        i += 1;
    }
    let word: String = c.iter().filter(|x| !x.is_ascii_digit()).collect();
    depth == 0 && (symbols > 1 || ["H", "N", "O", "F", "Cl", "Br", "I", "S", "P"].contains(&word.as_str()))
}

/// A raised or lowered piece of text as it is written: 10^{-34}, x^2, v_0, H2O, 1st.
pub(crate) fn script(inside: &str, up: bool, before: &str) -> String {
    let t = one_line(inside).replace('\u{2212}', "-");
    if t.is_empty() {
        return String::new();
    }
    if !up && t != "1" && t.chars().all(|c| c.is_ascii_digit()) && chemical(before) {
        return t;
    }
    if up && ["st", "nd", "rd", "th", "TM", "\u{2122}", "\u{ae}"].contains(&t.as_str()) {
        return t;
    }
    let mark = if up { '^' } else { '_' };
    if t.chars().count() == 1 { format!("{mark}{t}") } else { format!("{mark}{{{t}}}") }
}

/// HTML, XHTML or CNXML as the library's text (see the top of this file).
pub fn html_text(html: &str) -> String {
    text_within(html, (SPANNED, FILLED, WRITTEN + TIMES * html.len()))
}

fn text_within(html: &str, left: (usize, usize, usize)) -> String {
    let t = tokens(html);
    let mut r = Reader::new(Vec::new(), left);
    walk(&mut r, &t);
    while !r.tables.is_empty() {
        r.end_table();
    }
    let out = r.out.concat();
    // An empty heading is dropped.
    out.lines().filter(|l| !(l.starts_with('#') && l.trim_matches(['#', ' ']).is_empty())).collect::<Vec<_>>().join("\n")
}

/// Text collapsed as a browser shows it: runs of white space are one space.
fn flow(s: &str, after: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = after.is_empty() || after.ends_with(char::is_whitespace);
    for c in s.chars() {
        if c.is_whitespace() {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
    }
    out
}

fn walk(r: &mut Reader, t: &[Token]) {
    let mut i = 0;
    let mut titled = 0;
    while i < t.len() {
        match &t[i] {
            Token::Text(s) => {
                let s = flow(&entities(s), r.out.last().map_or("", String::as_str));
                r.push(&s);
            }
            Token::Open { name, attrs, empty } => {
                let class = attr(attrs, "class");
                let has = |c: &str| class.split_whitespace().any(|x| x == c);
                let void = *empty || VOID.contains(&name.as_str());
                // What isn't part of the page's words.
                if !void && (["style", "noscript", "annotation", "annotation-xml", "svg", "template", "metadata"].contains(&name.as_str()) || has("mw-editsection") || has("katex-html") || has("MathJax_Preview") || has("MJX_Assistive_MathML_hidden") || (attr(attrs, "aria-hidden") == "true" && name != "math") || (name == "sup" && has("reference"))) {
                    i = end_of(t, i);
                    continue;
                }
                match name.as_str() {
                    "script" => {
                        let kind = attr(attrs, "type");
                        let end = end_of(t, i);
                        if kind.starts_with("math/tex") {
                            // MathJax keeps the LaTeX here as it was typed; entities aren't decoded inside a script.
                            let s: String = t[i + 1..end].iter().filter_map(|x| if let Token::Text(s) = x { Some(s.as_str()) } else { None }).collect();
                            r.math(&tidy_tex(&s), kind.contains("mode=display"));
                        }
                        i = end;
                        continue;
                    }
                    "math" => {
                        let end = end_of(t, i);
                        let (tex, display) = math_of(&t[i..end]);
                        r.math(&tex, display || t[..i].iter().rev().take_while(|x| matches!(x, Token::Text(s) if s.trim().is_empty()) || matches!(x, Token::Open { name, .. } if name == "equation")).any(|x| matches!(x, Token::Open { .. })));
                        i = end;
                        continue;
                    }
                    "img" => {
                        let alt = attr(attrs, "alt");
                        if (class.contains("mwe-math") || has("tex") || has("latex") || has("math")) && !alt.trim().is_empty() {
                            let tex = tidy_tex(alt);
                            // Wikipedia puts this picture right after the MathML of the same equation.
                            if tex != r.last_math {
                                r.math(&tex, class.contains("display"));
                            }
                            r.last_math.clear();
                        }
                    }
                    "sup" | "sub" if !void => {
                        let end = end_of(t, i);
                        let inner = &t[i + 1..end];
                        let text = r.inside(inner);
                        // A footnote mark is a link ("[3]", "a"), not a power.
                        let note = name == "sup" && (text.trim().starts_with('[') || (inner.iter().any(|x| matches!(x, Token::Open { name, .. } if name == "a")) && text.trim().chars().count() <= 3));
                        if !note {
                            let s = script(&text, name == "sup", r.out.last().map_or("", String::as_str));
                            r.push(&s);
                        }
                        i = end;
                        continue;
                    }
                    "pre" | "code" if !void && (name == "pre" || attr(attrs, "display") == "block") => {
                        let end = end_of(t, i);
                        let mut code = String::new();
                        for x in &t[i + 1..end] {
                            match x {
                                Token::Text(s) => code.push_str(&entities(s)),
                                Token::Open { name, .. } if name == "br" || name == "newline" => code.push('\n'),
                                _ => {}
                            }
                        }
                        let code = code.trim_matches(['\n', '\r']).trim_end();
                        if !code.trim().is_empty() {
                            r.gap();
                            r.push(&fenced(code));
                            r.push("\n\n");
                        }
                        i = end;
                        continue;
                    }
                    "h1" | "h2" | "h3" | "h4" | "title" if !void => {
                        let end = end_of(t, i);
                        // A <title> in a page's head, or a title inside a title, is one heading, on one line.
                        let level = match name.as_str() { "h2" => 2, "h3" => 3, "h4" => 4, "title" => 1 + titled.min(3), _ => 1 };
                        let text = one_line(&r.inside(&t[i + 1..end]));
                        r.gap();
                        if !text.is_empty() {
                            if r.cells.is_empty() {
                                r.push(&format!("{} {text}", "#".repeat(level)));
                            } else {
                                r.push(&text);
                            }
                        }
                        r.push("\n\n");
                        i = end;
                        continue;
                    }
                    "table" if !void => {
                        r.gap();
                        r.tables.push(Table { rows: Vec::new(), down: Vec::new(), caption: String::new(), equation: has("ltx_eqn_table") });
                    }
                    "tr" | "row" if !r.tables.is_empty() => r.new_row(),
                    "td" | "th" | "entry" if !r.tables.is_empty() => {
                        let depth = r.tables.len();
                        if r.cells.last().is_some_and(|c| c.0 == depth) {
                            r.end_cell();
                        }
                        let n = |k: &str| attr(attrs, k).trim().parse::<usize>().unwrap_or(1).clamp(1, 50);
                        let down = if name == "entry" { attr(attrs, "morerows").trim().parse::<usize>().unwrap_or(0).min(49) + 1 } else { n("rowspan") };
                        r.cells.push((depth, n("colspan"), down));
                        r.out.push(String::new());
                        if void {
                            r.end_cell();
                        }
                    }
                    "caption" if !r.tables.is_empty() && !void => {
                        let end = end_of(t, i);
                        let c = r.inside(&t[i + 1..end]);
                        if let Some(x) = r.tables.last_mut() {
                            x.caption = c;
                        }
                        i = end;
                        continue;
                    }
                    "br" | "newline" => r.push("\n"),
                    n if BLOCK.contains(&n) => {
                        if ["section", "note", "example", "exercise"].contains(&n) && !void {
                            titled += 1;
                        }
                        r.gap();
                    }
                    _ => {}
                }
            }
            Token::Close(name) => match name.as_str() {
                "table" if !r.tables.is_empty() => r.end_table(),
                "tr" | "row" if !r.tables.is_empty() => {
                    let depth = r.tables.len();
                    while r.cells.last().is_some_and(|c| c.0 == depth) {
                        r.end_cell();
                    }
                }
                "td" | "th" | "entry" if r.cells.last().is_some_and(|c| c.0 == r.tables.len() && c.0 > 0) => r.end_cell(),
                n if BLOCK.contains(&n) => {
                    if ["section", "note", "example", "exercise"].contains(&n) {
                        titled = titled.saturating_sub(1);
                    }
                    r.gap();
                }
                _ => {}
            },
        }
        i += 1;
    }
}

/// Code between fences longer than any run of ` inside it.
pub fn fenced(code: &str) -> String {
    let mut run = 0;
    let mut most = 2;
    for c in code.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        most = most.max(run);
    }
    let f = "`".repeat(most + 1);
    format!("{f}\n{code}\n{f}")
}

/// Named characters pages use, beyond the five of XML.
const NAMED: &[(&str, &str)] = &[
    ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", " "), ("ensp", " "), ("emsp", " "), ("thinsp", " "), ("hairsp", " "), ("zwnj", ""), ("zwj", ""), ("shy", ""),
    ("minus", "-"), ("times", "\u{d7}"), ("divide", "\u{f7}"), ("deg", "\u{b0}"), ("plusmn", "\u{b1}"), ("mnplus", "\u{2213}"), ("middot", "\u{b7}"), ("sdot", "\u{22c5}"), ("micro", "\u{b5}"),
    ("sup1", "^1"), ("sup2", "^2"), ("sup3", "^3"), ("frac12", "1/2"), ("frac14", "1/4"), ("frac34", "3/4"), ("permil", "\u{2030}"), ("prime", "\u{2032}"), ("Prime", "\u{2033}"),
    ("le", "\u{2264}"), ("ge", "\u{2265}"), ("leq", "\u{2264}"), ("geq", "\u{2265}"), ("ne", "\u{2260}"), ("equiv", "\u{2261}"), ("asymp", "\u{2248}"), ("cong", "\u{2245}"), ("sim", "\u{223c}"), ("prop", "\u{221d}"),
    ("infin", "\u{221e}"), ("part", "\u{2202}"), ("nabla", "\u{2207}"), ("sum", "\u{2211}"), ("prod", "\u{220f}"), ("int", "\u{222b}"), ("radic", "\u{221a}"), ("forall", "\u{2200}"), ("exist", "\u{2203}"), ("empty", "\u{2205}"),
    ("isin", "\u{2208}"), ("notin", "\u{2209}"), ("ni", "\u{220b}"), ("sub", "\u{2282}"), ("sup", "\u{2283}"), ("sube", "\u{2286}"), ("supe", "\u{2287}"), ("nsub", "\u{2284}"), ("cap", "\u{2229}"), ("cup", "\u{222a}"),
    ("and", "\u{2227}"), ("or", "\u{2228}"), ("not", "\u{ac}"), ("oplus", "\u{2295}"), ("otimes", "\u{2297}"), ("perp", "\u{22a5}"), ("ang", "\u{2220}"), ("there4", "\u{2234}"), ("lang", "\u{27e8}"), ("rang", "\u{27e9}"),
    ("lceil", "\u{2308}"), ("rceil", "\u{2309}"), ("lfloor", "\u{230a}"), ("rfloor", "\u{230b}"), ("larr", "\u{2190}"), ("uarr", "\u{2191}"), ("rarr", "\u{2192}"), ("darr", "\u{2193}"), ("harr", "\u{2194}"),
    ("lArr", "\u{21d0}"), ("rArr", "\u{21d2}"), ("hArr", "\u{21d4}"), ("ndash", "\u{2013}"), ("mdash", "\u{2014}"), ("lsquo", "\u{2018}"), ("rsquo", "\u{2019}"), ("sbquo", "\u{201a}"), ("ldquo", "\u{201c}"), ("rdquo", "\u{201d}"),
    ("bdquo", "\u{201e}"), ("laquo", "\u{ab}"), ("raquo", "\u{bb}"), ("hellip", "\u{2026}"), ("bull", "\u{2022}"), ("dagger", "\u{2020}"), ("Dagger", "\u{2021}"), ("sect", "\u{a7}"), ("para", "\u{b6}"), ("copy", "\u{a9}"),
    ("reg", "\u{ae}"), ("trade", "\u{2122}"), ("euro", "\u{20ac}"), ("pound", "\u{a3}"), ("yen", "\u{a5}"), ("cent", "\u{a2}"), ("ordm", "\u{ba}"), ("ordf", "\u{aa}"), ("iexcl", "\u{a1}"), ("iquest", "\u{bf}"),
    ("alpha", "\u{3b1}"), ("beta", "\u{3b2}"), ("gamma", "\u{3b3}"), ("delta", "\u{3b4}"), ("epsilon", "\u{3b5}"), ("zeta", "\u{3b6}"), ("eta", "\u{3b7}"), ("theta", "\u{3b8}"), ("iota", "\u{3b9}"), ("kappa", "\u{3ba}"),
    ("lambda", "\u{3bb}"), ("mu", "\u{3bc}"), ("nu", "\u{3bd}"), ("xi", "\u{3be}"), ("omicron", "\u{3bf}"), ("pi", "\u{3c0}"), ("rho", "\u{3c1}"), ("sigmaf", "\u{3c2}"), ("sigma", "\u{3c3}"), ("tau", "\u{3c4}"),
    ("upsilon", "\u{3c5}"), ("phi", "\u{3c6}"), ("chi", "\u{3c7}"), ("psi", "\u{3c8}"), ("omega", "\u{3c9}"), ("thetasym", "\u{3d1}"), ("Gamma", "\u{393}"), ("Delta", "\u{394}"), ("Theta", "\u{398}"), ("Lambda", "\u{39b}"),
    ("Xi", "\u{39e}"), ("Pi", "\u{3a0}"), ("Sigma", "\u{3a3}"), ("Phi", "\u{3a6}"), ("Psi", "\u{3a8}"), ("Omega", "\u{3a9}"),
    ("Agrave", "\u{c0}"), ("Aacute", "\u{c1}"), ("Acirc", "\u{c2}"), ("Atilde", "\u{c3}"), ("Auml", "\u{c4}"), ("Aring", "\u{c5}"), ("AElig", "\u{c6}"), ("Ccedil", "\u{c7}"), ("Egrave", "\u{c8}"), ("Eacute", "\u{c9}"),
    ("Ecirc", "\u{ca}"), ("Euml", "\u{cb}"), ("Iacute", "\u{cd}"), ("Ntilde", "\u{d1}"), ("Oacute", "\u{d3}"), ("Ocirc", "\u{d4}"), ("Ouml", "\u{d6}"), ("Oslash", "\u{d8}"), ("Uacute", "\u{da}"), ("Uuml", "\u{dc}"),
    ("szlig", "\u{df}"), ("agrave", "\u{e0}"), ("aacute", "\u{e1}"), ("acirc", "\u{e2}"), ("atilde", "\u{e3}"), ("auml", "\u{e4}"), ("aring", "\u{e5}"), ("aelig", "\u{e6}"), ("ccedil", "\u{e7}"), ("egrave", "\u{e8}"),
    ("eacute", "\u{e9}"), ("ecirc", "\u{ea}"), ("euml", "\u{eb}"), ("igrave", "\u{ec}"), ("iacute", "\u{ed}"), ("icirc", "\u{ee}"), ("iuml", "\u{ef}"), ("ntilde", "\u{f1}"), ("ograve", "\u{f2}"), ("oacute", "\u{f3}"),
    ("ocirc", "\u{f4}"), ("otilde", "\u{f5}"), ("ouml", "\u{f6}"), ("oslash", "\u{f8}"), ("ugrave", "\u{f9}"), ("uacute", "\u{fa}"), ("ucirc", "\u{fb}"), ("uuml", "\u{fc}"), ("yacute", "\u{fd}"), ("yuml", "\u{ff}"),
    ("Scaron", "\u{160}"), ("scaron", "\u{161}"), ("OElig", "\u{152}"), ("oelig", "\u{153}"),
];

/// The named characters above and every numeric one; a name not known stays as written.
pub fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        // ';' within the next 12 bytes, found on bytes so the window never cuts a multi-byte character.
        let semi = rest.as_bytes().iter().take(12).position(|&c| c == b';');
        let found = semi.and_then(|semi| {
            let name = &rest[1..semi];
            let ch = if let Some(h) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(h, 16).ok().and_then(char::from_u32).map(String::from)
            } else if let Some(d) = name.strip_prefix('#') {
                d.parse::<u32>().ok().and_then(char::from_u32).map(String::from)
            } else {
                NAMED.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
            };
            ch.map(|c| (c, semi + 1))
        });
        match found {
            Some((c, n)) => {
                out.push_str(&c);
                rest = &rest[n..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(h: &str) -> String {
        html_text(h).split('\n').filter(|l| !l.trim().is_empty()).map(str::trim_end).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn indexes_in_maths_are_not_chemistry() {
        for (before, chem) in [("H", true), ("CaSO", true), ("Ca(OH)", true), ("(C6H12O", true), ("a gas (CO", true), ("W", false), ("xW", false), ("1)W", false), ("f(x)", false), ("()", false), ("Q", false), ("", false)] {
            assert_eq!(chemical(before), chem, "{before}");
        }
        assert_eq!(script("1", false, "N"), "_1");
    }

    #[test]
    fn wikipedia_source_arxiv_equation_tables_and_nested_tables() {
        let w = html_text(r#"<p><math display="block" data-mw='{"name":"math","body":{"extsrc":"\\nabla \\cdot \\mathbf{E} = \\frac{\\rho}{\\varepsilon_0}"}}'><mi>x</mi></math></p>"#);
        assert_eq!(w.trim(), "$$\n\\nabla \\cdot \\mathbf{E} = \\frac{\\rho}{\\varepsilon_0}\n$$");
        let a = html_text(r#"<p>So</p><table class="ltx_equationgroup ltx_eqn_table"><tr><td></td><td><math alttext="\displaystyle a_{1}"><mi>a</mi></math></td><td><math alttext="\displaystyle=b^{2}"><mi>b</mi></math></td><td rowspan="1">(4)</td></tr></table><p>holds.</p>"#);
        assert_eq!(a.trim(), "So\n\n$$\na_{1} =b^{2}\n$$\n(4)\n\nholds.");
        let n = html_text("<table><tr><th>Name</th><th>Water</th></tr><tr><td colspan=2>Identifiers</td></tr><tr><td>Parts</td><td><table><tr><td>O</td><td>1</td></tr><tr><td>H</td><td>2</td></tr></table></td></tr></table>");
        assert_eq!(n.trim(), "| Name | Water |\n|---|---|\n| Identifiers |  |\n| Parts | O; 1 H; 2 |");
    }

    #[test]
    fn powers_and_indexes_are_kept() {
        assert_eq!(flat("<p>h is 6.626 &times; 10<sup>&minus;34</sup> J s, x<sup>2</sup> + v<sub>0</sub></p>"), "h is 6.626 × 10^{-34} J s, x^2 + v_0");
        assert_eq!(flat("<p>H<sub>2</sub>SO<sub>4</sub>, Ca(OH)<sub>2</sub>, log<sub>2</sub>8, the 1<sup>st</sup>, Na<sup>+</sup></p>"), "H2SO4, Ca(OH)2, log_28, the 1st, Na^+");
        assert_eq!(flat("<p>It is 5 m<sup class=\"reference\"><a href=#n>[3]</a></sup> long<sup><a href='#f'>a</a></sup>.</p>"), "It is 5 m long.");
    }

    #[test]
    fn equations_come_from_the_pages_own_latex() {
        let wp = r#"<p>where <span class="mwe-math-element"><span class="mwe-math-mathml-inline"><math xmlns="x"><semantics><mrow><mfrac><mn>1</mn><mn>2</mn></mfrac></mrow><annotation encoding="application/x-tex">{\displaystyle {\frac {1}{2}}}</annotation></semantics></math></span><img class="mwe-math-fallback-image-inline" alt="{\displaystyle {\frac {1}{2}}}"></span> holds.</p>"#;
        assert_eq!(flat(wp), r"where ${\frac {1}{2}}$ holds.");
        let katex = r#"<span class="katex"><span class="katex-mathml"><math><semantics><mi>E</mi><annotation encoding="application/x-tex">E=mc^2</annotation></semantics></math></span><span class="katex-html" aria-hidden="true"><span>E=mc2</span></span></span>"#;
        assert_eq!(flat(katex), "$E=mc^2$");
        assert_eq!(flat(r#"<p>So<script type="math/tex; mode=display">a < b</script>and</p>"#), "So\n$$\na < b\n$$\nand");
        assert_eq!(flat(r#"<math alttext="\frac{a}{b}" display="block"><mfrac><mi>a</mi><mi>b</mi></mfrac></math>"#), "$$\n\\frac{a}{b}\n$$");
        assert_eq!(flat("<equation id='e'><m:math><m:mfrac><m:mn>1</m:mn><m:mn>2</m:mn></m:mfrac></m:math></equation>"), "$$\n\\frac{1}{2}\n$$");
        assert_eq!(tidy_tex("a = % first\n b \\% % \\c"), "a = b \\% \\c");
        assert_eq!(flat("<p>Written as \\(x^2\\) here.</p>"), "Written as \\(x^2\\) here.");
    }

    #[test]
    fn code_keeps_its_lines_and_tables_their_columns() {
        assert_eq!(flat("<p>Run:</p><pre><span>if a:</span>\n    # say it\n    b &lt; c\n</pre>"), "Run:\n```\nif a:\n    # say it\n    b < c\n```");
        let t = "<table><caption>Metals</caption><tr><th>Metal<th>Melts<th>Density<tr><td>Tin<td>232<td></td></tr><tr><td rowspan=2>Iron</td><td>1538</td><td>7.87</td></tr><tr><td colspan=2>x</td></tr></table>";
        assert_eq!(flat(t), "Metals\n| Metal | Melts | Density |\n|---|---|---|\n| Tin | 232 |  |\n| Iron | 1538 | 7.87 |\n| Iron | x | x |");
        assert_eq!(flat("<table><tr><td><p>One.</p><p>Two.</p></td></tr></table>"), "One.\nTwo.");
        assert_eq!(flat("<table><tgroup><thead><row><entry>a</entry><entry>b</entry></row></thead><tbody><row><entry>1</entry><entry>2</entry></row></tbody></tgroup></table>"), "| a | b |\n|---|---|\n| 1 | 2 |");
    }

    #[test]
    fn long_cells_are_said_once_and_a_page_keeps_to_its_limits() {
        let long = "word ".repeat(60);
        let t = html_text(&format!("<table><tr><td rowspan=2>{long}</td><td>a</td></tr><tr><td>b</td></tr><tr><td colspan=2>c</td></tr><tr><td>d</td><td>e</td></tr></table>"));
        assert_eq!(t.matches("word").count(), 60, "{t}");
        assert!(t.contains("|  | b |"), "{t}");
        let page = "<table><tr><td>a</td><td>b</td><td>c</td></tr><tr><td colspan=2>d</td></tr><tr><td>e</td></tr></table>";
        let within = |spans, blanks, bytes| text_within(page, (spans, blanks, bytes)).trim().to_string();
        assert_eq!(within(1, 3, 999), "| a | b | c |\n|---|---|---|\n| d | d |  |\n| e |  |  |");
        assert_eq!(within(0, 1, 999), "| a | b | c |\n|---|---|---|\n| d |\n| e |");
        assert!(within(1, 3, 20).len() <= 20);
    }

    #[test]
    fn odd_markup_never_loses_the_rest_of_the_page() {
        assert_eq!(flat("<p title='a > b'>One<!-- <p>no</p> --> 3 < 4 two</p><p>T&hellip; &alpha;&le;&bogus;</p>"), "One 3 < 4 two\nT\u{2026} α≤&bogus;");
        assert_eq!(flat("<h2>A long\n heading</h2><p>x</p><h2> </h2>"), "## A long heading\nx");
        for bad in ["<", "<p", "<table><tr><td>x", "<sup>", "<math><mi>x", "</td></table>", "<a =\u{e9}>x</a>", "<p '\u{65e5}'=>y"] {
            let _ = html_text(bad);
        }
        assert_eq!(flat("<table><tr><td>a<td>b"), "| a | b |\n|---|---|");
    }
}
