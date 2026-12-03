// compare-files.js: the compare_files tool ("Let Bob compare files", More tools; off by default). Two files side by
// side (two versions of a document, two lists, two settings files): what was added, taken out and changed, line by
// line and, inside a changed line, word by word, with Myers' difference as Bob walks it (so the same changes come out
// in the same places). Both files must be in the folders Bob may read (readRoots); nothing is changed.
//
// Not ported yet: Word, Excel, PowerPoint, OpenDocument, EPUB, RTF and PDF files, which Node reads as their words
// (doc-text.js); comparing one answers Unsupported by name.

use super::run_tools::{is_inside, is_sensitive};
use super::{unsupported, Built, Env};
use crate::js;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const MAX_LINES: usize = 50000;
pub const MAX_BYTES: u64 = 30 * 1024 * 1024;
const SHOW: usize = 14000;
const OFF: &str = "Comparing files is off. It's in Settings, How Bob works, 🧰 More tools: \"Let Bob compare files\".";
/// doc-text.js DOC_EXT.
const DOC_EXT: &[&str] = &["docx", "docm", "dotx", "xlsx", "xlsm", "pptx", "ppsx", "odt", "ods", "odp", "epub", "rtf", "pdf"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Same(usize, usize),
    Add(usize),
    Remove(usize),
}

/// Myers' difference: the shortest list of keep, add and remove steps from a to b; None when the two are too
/// different to walk (over 4000 changes).
pub fn diff<T: PartialEq>(a: &[T], b: &[T]) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as i64, b.len() as i64);
    let max = n + m;
    let off = max + 2;
    // Node's Map: a k with nothing set reads as undefined (None here).
    let mut v: Vec<Option<i64>> = vec![None; (2 * off + 1) as usize];
    let at = |v: &Vec<Option<i64>>, k: i64| v.get((k + off) as usize).copied().flatten();
    v[(1 + off) as usize] = Some(0);
    let mut trace: Vec<Vec<Option<i64>>> = vec![];
    let mut d = 0i64;
    'outer: while d <= max {
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let down = k == -d || (k != d && at(&v, k - 1).unwrap_or(-1) < at(&v, k + 1).unwrap_or(-1));
            let mut x = if down { at(&v, k + 1).unwrap_or(0) } else { at(&v, k - 1).unwrap_or(0) + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[(k + off) as usize] = Some(x);
            if x >= n && y >= m {
                break 'outer;
            }
            k += 2;
        }
        if d > 4000 {
            return None;
        }
        d += 1;
    }
    let mut ops = vec![];
    let (mut x, mut y) = (n, m);
    let mut d = trace.len() as i64 - 1;
    while d >= 0 && (x > 0 || y > 0) {
        let vd = &trace[d as usize];
        let k = x - y;
        let prev = if k == -d || (k != d && at(vd, k - 1).unwrap_or(-1) < at(vd, k + 1).unwrap_or(-1)) { k + 1 } else { k - 1 };
        let px = at(vd, prev).unwrap_or(0);
        let py = px - prev;
        while x > px && y > py {
            ops.push(Op::Same((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == px {
                ops.push(Op::Add((y - 1) as usize));
            } else {
                ops.push(Op::Remove((x - 1) as usize));
            }
        }
        x = px;
        y = py;
        d -= 1;
    }
    ops.reverse();
    Some(ops)
}

/// s.split(/(\s+)/): the words with the spaces between them kept as their own pieces; it always starts and ends with
/// a word, which may be empty.
fn split_spaces(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut in_space = false;
    for c in s.chars() {
        let sp = js::is_js_space(c);
        if sp != in_space {
            out.push(String::new());
            in_space = sp;
        }
        out.last_mut().unwrap().push(c);
    }
    if in_space {
        out.push(String::new());
    }
    out
}

/// Inside a changed line: [-old words-] {+new words+}.
pub fn word_diff(a: &str, b: &str) -> String {
    let (wa, wb) = (split_spaces(a), split_spaces(b));
    let Some(ops) = diff(&wa, &wb) else { return format!("[-{a}-] {{+{b}+}}") };
    let mut out = String::new();
    let mut run: Option<char> = None;
    let mut buf = String::new();
    let flush = |out: &mut String, run: &mut Option<char>, buf: &mut String| {
        match run {
            Some('-') => out.push_str(&format!("[-{buf}-]")),
            Some(_) => out.push_str(&format!("{{+{buf}+}}")),
            None => {}
        }
        *run = None;
        buf.clear();
    };
    for o in ops {
        let (kind, text) = match o {
            Op::Same(x, _) => {
                flush(&mut out, &mut run, &mut buf);
                out.push_str(&wa[x]);
                continue;
            }
            Op::Remove(x) => ('-', &wa[x]),
            Op::Add(y) => ('+', &wb[y]),
        };
        if run != Some(kind) {
            flush(&mut out, &mut run, &mut buf);
        }
        run = Some(kind);
        buf.push_str(text);
    }
    flush(&mut out, &mut run, &mut buf);
    out
}

pub struct Compared {
    pub same: bool,
    pub too_different: bool,
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub blocks: usize,
    pub text: String,
}

/// compareText: the differences, grouped, each with a line around it.
pub fn compare_text(text_a: &str, text_b: &str) -> Result<Compared, String> {
    let lines = |t: &str| -> Vec<String> { t.replace("\r\n", "\n").split('\n').map(str::to_string).collect() };
    let (a, b) = (lines(text_a), lines(text_b));
    if a.len() > MAX_LINES || b.len() > MAX_LINES {
        return Err("Those are over 50,000 lines; I compare files up to that.".into());
    }
    let Some(ops) = diff(&a, &b) else {
        return Ok(Compared { same: false, too_different: true, added: b.len(), removed: a.len(), changed: 0, blocks: 0, text: "These two are too different to line up: they look like different files, not two versions of one.".into() });
    };
    let (mut added, mut removed, mut changed) = (0, 0, 0);
    let mut blocks = vec![];
    let mut i = 0;
    while i < ops.len() {
        if matches!(ops[i], Op::Same(..)) {
            i += 1;
            continue;
        }
        let start = i;
        while i < ops.len() && !matches!(ops[i], Op::Same(..)) {
            i += 1;
        }
        let run = &ops[start..i];
        let minus: Vec<usize> = run.iter().filter_map(|o| if let Op::Remove(x) = o { Some(*x) } else { None }).collect();
        let plus: Vec<usize> = run.iter().filter_map(|o| if let Op::Add(y) = o { Some(*y) } else { None }).collect();
        let before = if start > 0 { Some(ops[start - 1]) } else { None };
        let (ba, bb) = match before {
            Some(Op::Same(x, y)) => (x as i64, y as i64),
            _ => (-1, -1),
        };
        let line_a = minus.first().map(|x| *x as i64).unwrap_or(ba + 1) + 1;
        let line_b = plus.first().map(|y| *y as i64).unwrap_or(bb + 1) + 1;
        let pairs = minus.len().min(plus.len());
        let mut lines = vec![];
        if let Some(Op::Same(x, _)) = before {
            lines.push(format!("  {}", a[x]));
        }
        for j in 0..pairs {
            lines.push(format!("~ {}", word_diff(&a[minus[j]], &b[plus[j]])));
            changed += 1;
        }
        for x in &minus[pairs..] {
            lines.push(format!("- {}", a[*x]));
            removed += 1;
        }
        for y in &plus[pairs..] {
            lines.push(format!("+ {}", b[*y]));
            added += 1;
        }
        if let Some(Op::Same(x, _)) = ops.get(i) {
            lines.push(format!("  {}", a[*x]));
        }
        blocks.push(format!("@ first file line {line_a}, second file line {line_b}\n{}", lines.join("\n")));
    }
    let same = blocks.is_empty();
    Ok(Compared { same, too_different: false, added, removed, changed, blocks: blocks.len(), text: if same { "They are the same, word for word.".into() } else { blocks.join("\n\n") } })
}

fn ext_of(f: &str) -> String {
    Path::new(&base(f)).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// path.basename.
fn base(p: &str) -> String {
    let t = p.trim_end_matches(['/', '\\']);
    t.rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

/// readSide: one file's text, with Node's checks.
fn read_side(env: &Env, file: Option<&Value>) -> Built<Result<String, String>> {
    let given = js::string_or_empty(file);
    if given.is_empty() || !js::is_abs(&given) {
        return Ok(Err("Give the full path to both files.".into()));
    }
    let f: PathBuf = js::resolve(Path::new(&given));
    let shown = js::ps(&f);
    if !js::exists(&f) {
        return Ok(Err(format!("There's no file at {shown}.")));
    }
    let roots: Vec<PathBuf> = env.cfg.get("readRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    if !roots.iter().any(|r| is_inside(r, &f)) {
        return Ok(Err(format!("I'm not allowed to read {shown}.")));
    }
    if is_sensitive(env, &f)? {
        return Ok(Err("One of those files holds keys or passwords, so it stays off-limits to me.".into()));
    }
    let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
    if size > MAX_BYTES {
        return Ok(Err(format!("{} is over 30 MB.", base(&shown))));
    }
    if DOC_EXT.contains(&ext_of(&shown).as_str()) {
        return unsupported(format!("comparing a .{} file by its words (doc-text.js)", ext_of(&shown)));
    }
    let buf = match std::fs::read(&f) {
        Ok(b) => b,
        Err(e) => return Ok(Err(e.to_string())),
    };
    if buf[..buf.len().min(4096)].contains(&0) {
        return Ok(Err(format!("{} isn't text (a picture or a program?), so I can't say what changed in words.", base(&shown))));
    }
    Ok(Ok(String::from_utf8_lossy(&buf).into_owned()))
}

/// compareTool's run: `on` is the switch.
pub fn run(env: &Env, args: &Value, on: bool) -> Built<Result<String, String>> {
    if !on {
        return Ok(Ok(OFF.into()));
    }
    let (first, second) = (args.get("first"), args.get("second"));
    let a = match read_side(env, first)? {
        Ok(t) => t,
        Err(e) => return Ok(Err(e)),
    };
    let b = match read_side(env, second)? {
        Ok(t) => t,
        Err(e) => return Ok(Err(e)),
    };
    let r = match compare_text(&a, &b) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let name = |v: Option<&Value>| base(&js::string(v));
    if r.same {
        return Ok(Ok(format!("{} and {} are the same, word for word.", name(first), name(second))));
    }
    if r.too_different {
        return Ok(Ok(r.text));
    }
    let body = if js::len16(&r.text) > SHOW { format!("{}\n[More changes not shown: {} places in all.]", js::slice(&r.text, SHOW), r.blocks) } else { r.text.clone() };
    let pl = |n: usize, one: &str, many: &str| if n == 1 { one.to_string() } else { many.to_string() };
    Ok(Ok(format!(
        "{} line{} changed, {} added, {} taken out, in {} place{}.\nKey: \"~\" a changed line, with [-old words-] {{+new words+}}; \"+\" added; \"-\" taken out; plain lines are around the change.\n\n{body}\n\nSay what changed in plain words, most important first. Don't paste this list back.",
        r.changed,
        pl(r.changed, "", "s"),
        r.added,
        r.removed,
        r.blocks,
        pl(r.blocks, "", "s")
    )))
}

/// The tool's summary line.
pub fn summary(args: &Value) -> String {
    let name = |k: &str| base(&js::string_or_empty(args.get(k)));
    format!("compare: {} with {}", name("first"), name("second"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_split_as_javascript_splits_them() {
        assert_eq!(split_spaces("a b"), vec!["a", " ", "b"]);
        assert_eq!(split_spaces(" a"), vec!["", " ", "a"]);
        assert_eq!(split_spaces("a "), vec!["a", " ", ""]);
        assert_eq!(split_spaces(""), vec![""]);
        assert_eq!(split_spaces("  "), vec!["", "  ", ""]);
        assert_eq!(split_spaces("a  b\tc"), vec!["a", "  ", "b", "\t", "c"]);
    }

    #[test]
    fn changes_come_out_as_bob_s_do() {
        // Answers taken from Bob's own compare-files.js.
        let r = compare_text("one\ntwo\nthree\nfour", "one\ntwo too\nthree\nfive\nsix").unwrap();
        assert_eq!((r.changed, r.added, r.removed, r.blocks), (2, 1, 0, 2));
        assert_eq!(r.text, "@ first file line 2, second file line 2\n  one\n~ two{+ too+}\n  three\n\n@ first file line 4, second file line 4\n  three\n~ [-four-]{+five+}\n+ six");
        let r = compare_text("a\nb\nc", "a\nc").unwrap();
        assert_eq!(r.text, "@ first file line 2, second file line 2\n  a\n- b\n  c");
        let r = compare_text("x\r\ny", "x\ny").unwrap();
        assert!(r.same);
        let r = compare_text("", "new").unwrap();
        assert_eq!(r.text, "@ first file line 1, second file line 1\n~ [--]{+new+}");
        let r = compare_text("a\nb\nc\nd\ne", "e\nd\nc\nb\na").unwrap();
        assert_eq!((r.changed, r.added, r.removed, r.blocks), (0, 4, 4, 2));
        assert_eq!(r.text, "@ first file line 1, second file line 1\n- a\n- b\n- c\n- d\n  e\n\n@ first file line 6, second file line 2\n  e\n+ d\n+ c\n+ b\n+ a");
        let r = compare_text("p q r\ns", "p  q r\nt\ns\nu").unwrap();
        assert_eq!((r.changed, r.added, r.removed, r.blocks), (1, 2, 0, 2));
        assert_eq!(r.text, "@ first file line 1, second file line 1\n~ p[- -]{+  +}q r\n+ t\n  s\n\n@ first file line 3, second file line 4\n  s\n+ u");
        assert_eq!(word_diff("the cat sat", "the dog sat down"), "the [-cat-]{+dog+} sat{+ down+}");
        assert_eq!(word_diff(" lead", "lead "), "[- -]lead{+ +}");
    }
}
