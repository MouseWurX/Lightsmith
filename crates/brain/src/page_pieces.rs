//! Cutting a document's text into the pieces the knowledge library stores and a brain reads facts from. A piece is about
//! a paragraph or two under its heading, and is never cut inside an equation, a code block, a table row or a proof:
//! half an equation reads like a whole one, and a fact taken from it is wrong.
//!
//! What it understands: "#" headings and underlined ones, ``` and ~~~ code, "$$", "\[" and "\begin{...}" equations,
//! "| a | b |" tables (a long one is cut between rows and every part repeats the header), text set in by four spaces
//! (code and layouts in manuals: its lines are kept), and "Proof ... QED".

/// The size a piece aims for (characters).
pub const PIECE: usize = 1100;
/// The most a piece grows to so an equation stays with the words that say what it is and what its letters mean, or so
/// code, a table or a proof stays whole.
pub const WHOLE: usize = 2400;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Math,
    Code,
    Table,
    /// Lines kept as they are (set-in text, verse, console output).
    Lines,
}

struct Unit {
    kind: Kind,
    text: String,
}

fn len(s: &str) -> usize {
    s.chars().count()
}

/// Text cut into pieces under headings: (heading, text), empty ones dropped.
pub fn pieces(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    // How far the whole document is set in (some manuals set everything in).
    let margin = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| indent(l)).min().unwrap_or(0);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut heading = String::new();
    let mut units: Vec<Unit> = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim_end();
        let t = l.trim_start();
        if t.is_empty() {
            end_para(&mut para, &mut units, margin);
            i += 1;
            continue;
        }
        // Code between fences: to the closing one, or the end.
        if let Some(f) = fence(t) {
            end_para(&mut para, &mut units, margin);
            let end = (i + 1..lines.len()).find(|&j| closes(lines[j], &f)).unwrap_or(lines.len());
            let body = lines[(i + 1).min(end)..end].join("\n");
            if !body.trim().is_empty() {
                units.push(Unit { kind: Kind::Code, text: body.trim_end().to_string() });
            }
            i = end + 1;
            continue;
        }
        // An equation on lines of its own.
        if let Some(end) = math_block(&lines, i) {
            end_para(&mut para, &mut units, margin);
            units.push(Unit { kind: Kind::Math, text: lines[i..=end].iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n") });
            i = end + 1;
            continue;
        }
        if t.starts_with('|') && t.len() > 1 && t.trim_end().ends_with('|') {
            end_para(&mut para, &mut units, margin);
            let end = (i..lines.len()).find(|&j| !lines[j].trim_start().starts_with('|')).unwrap_or(lines.len());
            units.push(Unit { kind: Kind::Table, text: lines[i..end].iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n") });
            i = end;
            continue;
        }
        let next = lines.get(i + 1).map(|x| x.trim()).unwrap_or("");
        let underline = para.is_empty() && indent(l) < margin + 4 && is_rule(next) && next.len() >= 3 && next.len() + 2 >= len(t) && !is_rule(t);
        let md = t.starts_with('#') && t.trim_start_matches('#').starts_with(' ') && indent(l) < margin + 4;
        if underline || md {
            end_para(&mut para, &mut units, margin);
            // A heading straight under another keeps it: words set as a heading are never dropped.
            let above = if units.is_empty() { std::mem::take(&mut heading) } else { String::new() };
            assemble(&mut units, &heading, &mut out);
            let own = t.trim_matches('#').trim();
            heading = if above.is_empty() || above == own || above.ends_with(&format!(": {own}")) || own.is_empty() {
                if own.is_empty() { above } else { own.to_string() }
            } else if len(&above) + len(own) < 160 {
                format!("{above}: {own}")
            } else {
                out.push((String::new(), above));
                own.to_string()
            };
            i += if underline { 2 } else { 1 };
            continue;
        }
        if is_rule(t) && t.len() >= 3 {
            // A rule across the page says nothing (a line under or over a title, a break).
            end_para(&mut para, &mut units, margin);
        } else {
            para.push(l);
        }
        i += 1;
    }
    end_para(&mut para, &mut units, margin);
    if units.is_empty() && !heading.is_empty() {
        out.push((String::new(), heading));
    } else {
        assemble(&mut units, &heading, &mut out);
    }
    out.into_iter().filter(|(_, t)| t.chars().any(char::is_alphanumeric)).collect()
}

fn indent(l: &str) -> usize {
    l.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// A line of one repeated mark: a heading's underline or a rule.
fn is_rule(t: &str) -> bool {
    t.chars().next().is_some_and(|f| "=-~^*_\"'+`:.#".contains(f) && t.chars().all(|c| c == f)) && t.len() >= 3
}

fn fence(t: &str) -> Option<String> {
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let f: String = t.chars().take_while(|x| *x == c).collect();
    (f.len() >= 3 && !t[f.len()..].contains('`')).then_some(f)
}

fn closes(l: &str, f: &str) -> bool {
    let t = l.trim();
    t.len() >= f.len() && t.starts_with(f) && t.chars().all(|c| f.starts_with(c))
}

/// The last line of the equation that starts on line `i`, when one does and it ends within 200 lines.
fn math_block(lines: &[&str], i: usize) -> Option<usize> {
    let t = lines[i].trim();
    let find = |close: &str, same: bool| (i..lines.len().min(i + 200)).find(|&j| (same || j > i) && lines[j].trim_end().trim_end_matches(['.', ',', ';']).ends_with(close));
    if let Some(r) = t.strip_prefix("$$") {
        return find("$$", len(r) >= 3 && r.trim_end_matches(['.', ',', ';']).ends_with("$$"));
    }
    if t.starts_with("\\[") {
        return (i..lines.len().min(i + 200)).find(|&j| lines[j].contains("\\]"));
    }
    if let Some(name) = t.strip_prefix("\\begin{").and_then(|r| r.split_once('}')).map(|x| x.0) {
        let n = name.trim_end_matches('*');
        if ["equation", "align", "gather", "multline", "eqnarray", "displaymath", "math", "alignat", "flalign", "matrix", "pmatrix", "bmatrix", "cases", "array", "split", "aligned"].contains(&n) {
            let end = format!("\\end{{{name}}}");
            return (i..lines.len().min(i + 200)).find(|&j| lines[j].contains(&end));
        }
    }
    None
}

fn end_para(para: &mut Vec<&str>, units: &mut Vec<Unit>, margin: usize) {
    if para.is_empty() {
        return;
    }
    let lines = std::mem::take(para);
    // Set in by four spaces or more, or a console session: the lines matter.
    if lines.iter().all(|l| indent(l) >= margin + 4) || lines[0].trim_start().starts_with(">>> ") || lines[0].trim_start().starts_with("$ ") {
        let least = lines.iter().map(|l| indent(l)).min().unwrap_or(0);
        let text = lines.iter().map(|l| strip_indent(l, least)).collect::<Vec<_>>().join("\n");
        match units.last_mut() {
            // One block with blank lines in it.
            Some(u) if u.kind == Kind::Lines => {
                u.text.push_str("\n\n");
                u.text.push_str(&text);
            }
            _ => units.push(Unit { kind: Kind::Lines, text }),
        }
        return;
    }
    let mut text = String::new();
    for l in &lines {
        // Each point of a list keeps its own line.
        if !text.is_empty() {
            text.push(if is_point(l.trim_start()) { '\n' } else { ' ' });
        }
        text.push_str(&l.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    units.push(Unit { kind: Kind::Text, text });
}

/// "- point", "* point" or "3. point".
fn is_point(t: &str) -> bool {
    ["- ", "* ", "+ ", "\u{2022} "].iter().any(|m| t.starts_with(m)) || t.split_once(['.', ')']).is_some_and(|(n, r)| (1..=2).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit()) && r.starts_with(' '))
}

fn strip_indent(l: &str, n: usize) -> &str {
    let mut left = n;
    for (i, c) in l.char_indices() {
        let w = if c == '\t' { 4 } else { 1 };
        if left < w || !c.is_whitespace() {
            return &l[i..];
        }
        left -= w;
    }
    ""
}

/// Words that carry on from the equation above them: what its letters mean.
fn carries_on(t: &str) -> bool {
    let first: String = t.chars().take_while(|c| c.is_alphabetic()).collect::<String>();
    ["where", "with", "here", "in", "for", "if", "and", "so", "when", "provided", "which", "whose", "subject", "then"].contains(&first.to_lowercase().as_str())
}

fn starts_proof(t: &str) -> bool {
    let t = t.trim_start_matches(['*', '_']);
    t.starts_with("Proof") && t[5..].starts_with([' ', '.', ':', '*', '_', '\n'])
}

fn ends_proof(t: &str) -> bool {
    let t = t.trim_end_matches(['.', '$', ' ', '*', '\n']);
    ["\u{220e}", "\u{25a1}", "\u{25a0}", "\u{25fb}", "QED", "Q.E.D", "q.e.d", "\\square", "\\blacksquare", "\\qed", "\\Box", "\\qedhere"].iter().any(|m| t.ends_with(m))
}

/// Puts a heading's units together into pieces.
fn assemble(units: &mut Vec<Unit>, heading: &str, out: &mut Vec<(String, String)>) {
    let units = std::mem::take(units);
    let mut cur = String::new();
    let mut last = Kind::Text;
    let mut flush = |cur: &mut String| {
        if !cur.trim().is_empty() {
            out.push((heading.to_string(), std::mem::take(cur)));
        }
        cur.clear();
    };
    let mut i = 0;
    while i < units.len() {
        let u = &units[i];
        // A whole proof is one block when its end is in reach.
        if u.kind == Kind::Text && starts_proof(&u.text) {
            let mut size = 0;
            let end = units[i..].iter().position(|x| {
                size += len(&x.text) + 1;
                size > WHOLE * 2 || ends_proof(&x.text)
            });
            if let Some(n) = end.filter(|_| size <= WHOLE * 2) {
                let whole = units[i..=i + n].iter().map(shown).collect::<Vec<_>>().join("\n");
                if !cur.is_empty() && len(&cur) + len(&whole) > WHOLE {
                    flush(&mut cur);
                }
                add(&mut cur, &whole, Kind::Lines, last);
                last = Kind::Lines;
                i += n + 1;
                if len(&cur) > PIECE {
                    flush(&mut cur);
                }
                continue;
            }
        }
        let size = len(&u.text);
        // An equation joins the words before it, and the words that explain it join the equation.
        let tied = !cur.is_empty() && (u.kind == Kind::Math || (last == Kind::Math && u.kind == Kind::Text && carries_on(&u.text)));
        let room = if tied { WHOLE } else { PIECE };
        if !cur.is_empty() && len(&cur) + size + 1 > room {
            // The sentence that leads into an equation goes with it to the next piece.
            let lead = if u.kind == Kind::Math && last == Kind::Text { lead_in(&mut cur) } else { String::new() };
            flush(&mut cur);
            cur = lead;
            last = Kind::Text;
        }
        match u.kind {
            Kind::Text => {
                let mut rest = u.text.as_str();
                while len(rest) > PIECE && !(tied && len(&cur) + len(rest) < WHOLE) {
                    let cut = cut_at(rest, PIECE);
                    if cut >= rest.len() {
                        break;
                    }
                    let (a, b) = rest.split_at(cut);
                    add(&mut cur, a.trim(), Kind::Text, last);
                    flush(&mut cur);
                    last = Kind::Text;
                    rest = b.trim();
                }
                add(&mut cur, rest, Kind::Text, last);
            }
            Kind::Math => add(&mut cur, &u.text, Kind::Math, last),
            Kind::Code | Kind::Lines | Kind::Table => {
                let parts = match u.kind {
                    Kind::Table => table_parts(&u.text),
                    _ if size > WHOLE => line_parts(&u.text),
                    _ => vec![u.text.clone()],
                };
                let n = parts.len();
                for (k, p) in parts.into_iter().enumerate() {
                    add(&mut cur, &shown(&Unit { kind: u.kind, text: p }), u.kind, last);
                    if k + 1 < n {
                        flush(&mut cur);
                    }
                    last = u.kind;
                }
            }
        }
        last = u.kind;
        i += 1;
    }
    flush(&mut cur);
}

/// The last sentence of a piece, taken off it, when it is short and leads into what follows (it ends in no full stop, or
/// in a colon), and something is left before it.
fn lead_in(cur: &mut String) -> String {
    if cur.ends_with(['.', '!', '?']) {
        return String::new();
    }
    let keep = protected(cur);
    let at = cur.char_indices().filter(|(i, c)| *c == ' ' && sentence_end(cur, *i) && !within(&keep, *i)).map(|(i, _)| i).last();
    match at {
        Some(p) if len(&cur[p..]) < 500 => {
            let lead = cur[p..].trim().to_string();
            cur.truncate(p);
            lead
        }
        _ => String::new(),
    }
}

fn shown(u: &Unit) -> String {
    if u.kind == Kind::Code { crate::page_html::fenced(&u.text) } else { u.text.clone() }
}

fn add(cur: &mut String, text: &str, kind: Kind, last: Kind) {
    if text.is_empty() {
        return;
    }
    if !cur.is_empty() {
        cur.push(if kind == Kind::Text && last == Kind::Text { ' ' } else { '\n' });
    }
    cur.push_str(text);
}

/// A table cut between rows, its header (the first row, and the |---| line under it) on every part.
fn table_parts(t: &str) -> Vec<String> {
    let rows: Vec<&str> = t.lines().collect();
    let ruled = rows.get(1).is_some_and(|r| r.chars().all(|c| "|-: ".contains(c)));
    let head = if ruled { rows[..2].join("\n") } else { String::new() };
    let mut out = Vec::new();
    let mut cur = head.clone();
    for r in rows.iter().skip(if ruled { 2 } else { 0 }) {
        if len(&cur) > len(&head) && len(&cur) + len(r) + 1 > PIECE.max(len(&head) * 2) {
            out.push(std::mem::replace(&mut cur, head.clone()));
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(r);
    }
    out.push(cur);
    out
}

/// Long code or set-in text cut between lines, at a blank line where there is one.
fn line_parts(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut size = 0;
    for l in t.lines() {
        if size + len(l) + 1 > PIECE && !cur.is_empty() {
            // Back to the last blank line, or line that starts a new block, in the second half.
            let half = cur.len() / 2;
            let at = (half..cur.len()).rev().find(|&k| cur[k].trim().is_empty()).or_else(|| (half.max(1)..cur.len()).rev().find(|&k| indent(cur[k]) == 0)).unwrap_or(cur.len());
            let rest = cur.split_off(at);
            out.push(cur.join("\n").trim_matches('\n').to_string());
            cur = rest.into_iter().skip_while(|l| l.trim().is_empty()).collect();
            size = cur.iter().map(|l| len(l) + 1).sum();
        }
        size += len(l) + 1;
        cur.push(l);
    }
    out.push(cur.join("\n").trim_end().to_string());
    out.retain(|p| !p.trim().is_empty());
    out
}

/// The byte ranges of a text that are never cut: equations between $ signs or \( \), and `code`.
fn protected(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let close = match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'(') => s[i..].find("\\)").map(|p| i + p + 2),
            b'\\' if b.get(i + 1) == Some(&b'[') => s[i..].find("\\]").map(|p| i + p + 2),
            b'\\' => {
                i += 2;
                continue;
            }
            b'$' if s[i..].starts_with("$$") => s[i + 2..].find("$$").map(|p| i + p + 4),
            // As pandoc reads it, so "$5 and $6" is money: no space just inside either mark, no digit after.
            b'$' if b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace()) => {
                let mut j = i + 1;
                let mut end = None;
                while j < b.len() {
                    match b[j] {
                        b'\\' => j += 1,
                        b'$' if !b[j - 1].is_ascii_whitespace() && !b.get(j + 1).is_some_and(u8::is_ascii_digit) => {
                            end = Some(j + 1);
                            break;
                        }
                        b'$' => break,
                        _ => {}
                    }
                    j += 1;
                }
                end
            }
            b'`' => {
                let n = b[i..].iter().take_while(|c| **c == b'`').count();
                s[i + n..].find(&"`".repeat(n)).map(|p| i + p + 2 * n)
            }
            _ => None,
        };
        match close {
            Some(e) => {
                out.push((i, e));
                i = e;
            }
            None => i += 1,
        }
    }
    out
}

fn within(p: &[(usize, usize)], at: usize) -> bool {
    p.iter().any(|(a, z)| *a < at && at < *z)
}

/// Whether the space at `at` follows the end of a sentence (not "Fig. 2", "e.g. this" or an initial).
fn sentence_end(s: &str, at: usize) -> bool {
    let before = &s[..at];
    let Some(mark) = before.chars().last().filter(|c| ['.', '?', '!'].contains(c)) else { return before.ends_with([')', '"', '\u{201d}']) && before.trim_end_matches([')', '"', '\u{201d}']).ends_with(['.', '?', '!']) };
    let after = s[at..].trim_start().chars().next();
    if mark != '.' {
        return true;
    }
    let word = before[..before.len() - 1].rsplit(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
    let short = ["Fig", "Figs", "Eq", "Eqs", "Sec", "Ch", "Ref", "Refs", "No", "Dr", "Mr", "Mrs", "Ms", "Prof", "St", "vs", "cf", "al", "approx", "resp", "Thm", "Def", "Prop", "Lem", "Cor", "ca", "Vol", "pp", "p", "ed", "eds", "i.e", "e.g", "viz", "Inc", "Ltd", "Jr"];
    !(short.contains(&word) || (word.chars().count() == 1 && word.chars().all(char::is_uppercase)) || after.is_some_and(char::is_lowercase))
}

/// A piece's sentences, in order; a line (a table's row, a heading) ends one too. Never cut inside an equation or `code`.
pub fn sentences(s: &str) -> Vec<&str> {
    let keep = protected(s);
    let mut out = Vec::new();
    let mut from = 0;
    for (i, c) in s.char_indices().filter(|(_, c)| [' ', '\n'].contains(c)) {
        if i > from && !within(&keep, i) && (c == '\n' || sentence_end(s, i)) {
            out.push(s[from..i].trim());
            from = i + 1;
        }
    }
    out.push(s[from..].trim());
    out.retain(|x| !x.is_empty());
    out
}

/// A byte index about `n` characters in where a paragraph can be cut: after the last sentence in the second half, else
/// after a ";" or ",", else at a space, never inside an equation or `code`. When everything up to `n` is one
/// equation, the cut goes after it.
pub fn cut_at(s: &str, n: usize) -> usize {
    let end = s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len());
    let half = s.char_indices().nth(n / 2).map(|(i, _)| i).unwrap_or(0);
    let keep = protected(s);
    let spaces: Vec<usize> = s.char_indices().take_while(|(i, _)| *i < end).filter(|(i, c)| [' ', '\n'].contains(c) && *i > 0 && !within(&keep, *i)).map(|(i, _)| i).collect();
    let late = || spaces.iter().rev().copied().take_while(|p| *p > half);
    if let Some(p) = late().find(|p| s.as_bytes()[*p] == b'\n' || sentence_end(s, *p)) {
        return p;
    }
    if let Some(p) = late().find(|p| s[..*p].ends_with([';', ':'])).or_else(|| late().find(|p| s[..*p].ends_with(','))) {
        return p;
    }
    if let Some(p) = late().next().or_else(|| spaces.last().copied()) {
        return p;
    }
    // No space to cut at so far: the first one after.
    s.char_indices().skip_while(|(i, _)| *i < end).find(|(i, c)| *c == ' ' && !within(&keep, *i)).map(|(i, _)| i).unwrap_or(s.len())
}

/// reStructuredText (Python's and its projects' manuals) in the form `pieces` reads: ".. math::" and :math:`x` as
/// $ equations, code directives, "::" blocks and doctests between fences, drawn tables kept as they stand, and the
/// directives that only steer Sphinx left out.
pub fn rst_text(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end()).collect();
    let mut out = String::new();
    let mut i = 0;
    let block_end = |from: usize, base: usize| {
        let mut e = from;
        let mut j = from;
        while j < lines.len() && (lines[j].trim().is_empty() || indent(lines[j]) > base) {
            if !lines[j].trim().is_empty() {
                e = j + 1;
            }
            j += 1;
        }
        e
    };
    let dedent = |a: usize, z: usize| -> String {
        let least = lines[a..z].iter().filter(|l| !l.trim().is_empty()).map(|l| indent(l)).min().unwrap_or(0);
        lines[a..z].iter().map(|l| strip_indent(l, least)).collect::<Vec<_>>().join("\n").trim_matches('\n').to_string()
    };
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim_start();
        let base = indent(l);
        if let Some(d) = t.strip_prefix(".. ") {
            let (name, arg) = d.split_once("::").map(|(n, a)| (n.trim(), a.trim())).unwrap_or(("", ""));
            // Its options (":label: x") come first, then a blank line, then its text.
            let end = block_end(i + 1, base);
            let mut a = i + 1;
            while a < end && lines[a].trim_start().starts_with(':') && lines[a].trim_start()[1..].contains(':') {
                a += 1;
                // An option's text can run over lines set in deeper.
                while a < end && !lines[a].trim().is_empty() && !lines[a].trim_start().starts_with(':') && a > i + 1 && indent(lines[a]) > indent(lines[i + 1]) {
                    a += 1;
                }
            }
            match name {
                "math" => {
                    let mut tex = dedent(a, end);
                    if !arg.is_empty() {
                        tex = format!("{arg}\n{tex}");
                    }
                    // Blank lines part equations; a "%" at a line's end is LaTeX's "no space here".
                    for eq in tex.split("\n\n").filter(|e| !e.trim().is_empty()) {
                        let eq: Vec<&str> = eq.lines().map(|l| uncommented(l).trim()).filter(|l| !l.is_empty()).collect();
                        out.push_str(&format!("\n$$\n{}\n$$\n\n", eq.join("\n")));
                    }
                }
                "code-block" | "code" | "sourcecode" | "plot" | "ipython" | "doctest" | "testcode" | "testoutput" | "parsed-literal" | "highlight" | "prompt" | "productionlist" | "jupyter-execute" => {
                    let code = dedent(a, end);
                    if !code.trim().is_empty() {
                        out.push_str(&format!("\n{}\n\n", crate::page_html::fenced(&code)));
                    }
                }
                // A note, a function's entry, a table: its words count, without its set-in.
                "note" | "warning" | "tip" | "important" | "hint" | "caution" | "danger" | "attention" | "seealso" | "admonition" | "versionadded" | "versionchanged" | "deprecated" | "deprecated-removed" | "rubric" | "topic" | "sidebar" | "table" | "list-table" | "csv-table" | "container" | "math-block" | "epigraph" | "only" => {
                    out.push_str(&format!("\n{}\n\n{}\n\n", inline(arg), rst_text(&dedent(a, end))));
                }
                n if n.contains("function") || n.contains("class") || n.contains("method") || n.contains("attribute") || n.contains("data") || n.contains("exception") || n.contains("option") || n.contains("module") && !arg.is_empty() && end > a || n.contains("opcode") || n.contains("describe") || n.contains("envvar") || n.contains("macro") || n.contains("type") => {
                    // Several signatures can share one entry, on the lines right under the first.
                    out.push_str(&format!("\n``{arg}``\n\n{}\n\n", rst_text(&dedent(a, end))));
                }
                _ => {}
            }
            i = end.max(i + 1);
            continue;
        }
        // A table drawn with = or + lines: kept as it stands.
        let simple = |t: &str| t.starts_with("==") && t.contains(' ') && t.chars().all(|c| c == '=' || c == ' ');
        let grid = |t: &str| t.starts_with("+-") && t.ends_with('+') && t.chars().all(|c| "+-=".contains(c));
        if simple(t) || grid(t) {
            let last = (i + 1..lines.len()).take_while(|&j| !(lines[j].trim().is_empty() && lines[j - 1].trim_start().starts_with(['=', '+']) && j > i + 2)).last().unwrap_or(i);
            out.push_str(&format!("\n{}\n\n", crate::page_html::fenced(&inline(&dedent(i, last + 1)))));
            i = last + 1;
            continue;
        }
        if t.starts_with(">>> ") {
            let end = (i..lines.len()).find(|&j| lines[j].trim().is_empty() && !lines.get(j + 1).is_some_and(|n| n.trim_start().starts_with(">>>") && indent(n) == base)).unwrap_or(lines.len());
            out.push_str(&format!("\n{}\n\n", crate::page_html::fenced(&dedent(i, end))));
            i = end;
            continue;
        }
        out.push_str(&inline(l));
        out.push('\n');
        i += 1;
        // "...as follows::" and a set-in block: that block is code.
        if t.ends_with("::") && lines.get(i).is_some_and(|n| n.trim().is_empty()) {
            let end = block_end(i, base);
            if end > i {
                out.truncate(out.trim_end().len());
                out.truncate(out.len() - if t == "::" { 2 } else { 1 });
                out.push_str(&format!("\n\n{}\n\n", crate::page_html::fenced(&dedent(i, end))));
                i = end;
            }
        }
    }
    out
}

/// A LaTeX line without its comment.
pub(crate) fn uncommented(l: &str) -> &str {
    let b = l.as_bytes();
    (0..b.len()).find(|&i| b[i] == b'%' && (i == 0 || b[i - 1] != b'\\')).map(|i| &l[..i]).unwrap_or(l)
}

/// :math:`x` as $x$ and :func:`x` or `x <address>`_ as the words they show.
fn inline(l: &str) -> String {
    fn re(p: &'static str, c: &'static std::sync::OnceLock<regex::Regex>) -> &'static regex::Regex {
        c.get_or_init(|| regex::Regex::new(p).expect("a fixed pattern"))
    }
    static MATH: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static ROLE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static LINK: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if !l.contains('`') {
        return l.to_string();
    }
    let l = re(r":math:`([^`]+)`", &MATH).replace_all(l, |c: &regex::Captures| format!("${}$", c[1].trim()));
    let l = re(r":[a-zA-Z][a-zA-Z:+.-]*:`[~!]?([^`<]*[^`<\s])(?:\s*<[^`]*>)?`", &ROLE).replace_all(&l, "`$1`").into_owned();
    re(r"`([^`<]+?)\s*<[^`>]*>`__?", &LINK).replace_all(&l, "$1").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(p: &[(String, String)]) {
        for (_, t) in p {
            assert_eq!(t.matches("$$").count() % 2, 0, "{t}");
            assert_eq!(t.replace("$$", "").replace("\\$", "").matches('$').count() % 2, 0, "{t}");
            assert_eq!(t.matches("```").count() % 2, 0, "{t}");
        }
    }

    #[test]
    fn an_equation_is_never_cut_and_keeps_its_words() {
        // Every length of lead-in, so the cut falls on every part of the equation.
        let eq = r"$f(x) = \frac{1}{\sigma \sqrt{2 \pi}} e^{-\frac{(x - \mu)^2}{2 \sigma^2}}. It ends$";
        for n in 0..260 {
            let t = format!("{} {eq} is the density. {}", "word ".repeat(n), "More words follow. ".repeat(80));
            let p = pieces(&t);
            whole(&p);
            assert_eq!(p.iter().filter(|x| x.1.contains(eq)).count(), 1, "{n}");
        }
        for n in [10, 180, 218, 219, 400] {
            let t = format!("{}. The force is given by\n\n$$\nF = G \\frac{{m_1 m_2}}{{r^2}}\n$$\n\nwhere G is the constant.\n\n{}", "word ".repeat(n), "Next words. ".repeat(100));
            let p = pieces(&t);
            whole(&p);
            assert!(p.iter().any(|x| x.1.contains("given by\n$$\nF = G \\frac{m_1 m_2}{r^2}\n$$\nwhere G is")), "{n}: {p:#?}");
        }
    }

    #[test]
    fn code_keeps_its_lines_and_its_comments_are_not_headings() {
        let t = "# Loops\n\nRun this:\n\n```bash\n# delete the old file\nrm x\nif a; then\n    b\nfi\n```\n\nDone.";
        assert_eq!(pieces(t), vec![("Loops".into(), "Run this:\n```\n# delete the old file\nrm x\nif a; then\n    b\nfi\n```\nDone.".into())]);
        let code = (0..200).map(|i| format!("    let x{i} = {i}; // a longer line of code\n{}", if i % 9 == 0 { "\n" } else { "" })).collect::<String>();
        let p = pieces(&format!("# A\n\n```\n{code}```\n"));
        assert!(p.len() > 3);
        whole(&p);
        assert_eq!(p.iter().flat_map(|x| x.1.lines()).filter(|l| l.contains("let x") && l.ends_with("line of code")).count(), 200);
        assert_eq!(pieces("To list:\n\n     $ ls -l\n     total 0\n\nThen stop."), vec![("".into(), "To list:\n$ ls -l\ntotal 0\nThen stop.".into())]);
    }

    #[test]
    fn a_long_table_is_cut_between_rows_with_its_header() {
        let t = format!("| Metal | Melts |\n|---|---|\n{}", (0..150).map(|i| format!("| Metal number {i} | {i} |\n")).collect::<String>());
        let p = pieces(&t);
        assert!(p.len() > 2);
        assert!(p.iter().all(|x| x.1.starts_with("| Metal | Melts |\n|---|---|\n| Metal number") && x.1.ends_with('|')));
        assert_eq!(p.iter().map(|x| x.1.lines().count() - 2).sum::<usize>(), 150);
    }

    #[test]
    fn a_heading_right_under_another_is_kept() {
        let p = pieces("# Chapter 2\n\n# Areas\n\nA square of side a has area a^2.\n\n# Areas\n\n# Areas\n\nAs above.\n\n# The end");
        let heads: Vec<&str> = p.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(heads, ["Chapter 2: Areas", "Areas", ""]);
        assert_eq!(p[2].1, "The end");
    }

    #[test]
    fn a_proof_stays_whole() {
        let t = format!("{}\n\nProof. {}\n\n$$\na = b\n$$\n\nThis ends it. ∎\n\nAfter.", "Words before. ".repeat(60), "A step is made. ".repeat(70));
        let p = pieces(&t);
        assert!(p.iter().any(|x| x.1.contains("Proof. ") && x.1.contains('∎')), "{p:#?}");
    }

    #[test]
    fn sentences_end_where_they_end() {
        let s = format!("{}See Fig. 2 and J. Smith et al. for it, e.g. this one which goes on and on and on for ever", "Words are here. ".repeat(6));
        assert_eq!(&s[..cut_at(&s, 150)], "Words are here. ".repeat(6).trim_end());
        assert_eq!(cut_at(&"x".repeat(50), 10), 50);
        assert_eq!(protected("costs $5 and $6 more"), vec![]);
        assert_eq!(protected("so $x$, $y$."), vec![(3, 6), (8, 11)]);
    }

    #[test]
    fn restructured_text_maths_and_code() {
        let t = "Title\n=====\n\n.. currentmodule:: x\n\nThe value :math:`y[k]` of :func:`~a.fft` is\n\n.. math::\n   :label: one\n\n   y = % note\n   \\frac{a}{b}\n\nand code::\n\n    # not a heading\n    run()\n\n>>> f(1)\n2\n\nSee `the page <https://x.y>`_.\n";
        let p = pieces(&rst_text(t));
        assert_eq!(p, vec![("Title".into(), "The value $y[k]$ of `a.fft` is\n$$\ny =\n\\frac{a}{b}\n$$\nand code:\n```\n# not a heading\nrun()\n```\n```\n>>> f(1)\n2\n```\nSee the page.".into())]);
        assert!(rst_text("==== ====\na    b\n==== ====\n1    2\n==== ====\n\nx").contains("1    2\n==== ====\n```"));
    }
}
