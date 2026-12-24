// doc-text.js: the words in documents, with nothing extra installed. Word (.docx .docm .dotx), Excel (.xlsx .xlsm),
// PowerPoint (.pptx .ppsx), OpenDocument (.odt .ods .odp), e-books (.epub), Rich Text (.rtf) and PDF. The Office
// formats are zips of XML, read in memory with the sizes capped as they inflate; PDF is read the simple way (the text
// drawing commands of each page with the fonts' ToUnicode maps and widths).
//
// Ported as Node runs it. His patterns are copied as written and turned into Rust ones by `tr`: JavaScript's \s (which
// takes U+00A0 and U+FEFF, not U+0085), its ASCII \b, \d and \w. A PDF and an RTF file are Latin-1 strings in Node, one
// character a byte, so their patterns run on the bytes (regex::bytes, Unicode off) and come out the same. Node's
// strings are UTF-16: the words from a PDF font map, an RTF \u and an XML &#...; are kept as UTF-16 units until the end,
// so two halves of a pair join as they do in Node. Quirks kept: "&constructor;" reads as Node's
// "function Object() { [native code] }" (his entity table is a plain object); an indirect /Length (`12 0 R`) is read
// as its first digit (his lookahead) and the stream then runs to "endstream"; a cut-off Flate stream gives the words
// before the cut (Node's Z_SYNC_FLUSH retry); a broken %-escape in an e-book's chapter list stops the reading with
// "URI malformed" (decodeURIComponent's throw).
//
// Where Lightsmith differs, only where Node can't give an answer: a lone half of a UTF-16 pair left at the end reads as
// U+FFFD (Rust strings can't hold one; JSON can't carry one either); a spreadsheet cell reference past column
// 1,048,576 is read there (Node would fill an array until it ran out of memory); a font map range with codes past
// 2^53 is skipped (Node's loop never ends there).

use fancy_regex::Regex as FRegex;
use regex::bytes::Regex as BRegex;
use regex::Regex;
use super::pdf_glyphs;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;

pub const DOC_EXT: [&str; 13] = ["docx", "docm", "dotx", "xlsx", "xlsm", "pptx", "ppsx", "odt", "ods", "odp", "epub", "rtf", "pdf"];
pub const OLD_EXT: [&str; 3] = ["doc", "xls", "ppt"];
/// The file itself.
pub const MAX_DOC_BYTES: u64 = 50 * 1024 * 1024;
/// Everything taken out of one zip, together.
const MAX_UNZIPPED: u64 = 200 * 1024 * 1024;
/// An entry may grow up to this many times its packed size.
const MAX_RATIO: u64 = 200;
/// Characters (UTF-16 units) kept from one document.
pub const MAX_OUT: usize = 2_000_000;
const OFFICE_HINT: &str = "The Office documents Hand (Settings, Hands) reads it with LibreOffice.";

/// What doc-text.js throws: its message, and whether it is a DocError (plain words) or another error on the way
/// (decodeURIComponent's URIError). Bob's tools show the message either way.
#[derive(Debug, Clone, PartialEq)]
pub struct DocErr {
    pub message: String,
    pub plain: bool,
}

type R<T> = Result<T, DocErr>;

fn doc_err<T>(m: impl Into<String>) -> R<T> {
    Err(DocErr { message: m.into(), plain: true })
}

/// path.extname(f).slice(1).toLowerCase().
pub fn ext_of(f: &str) -> String {
    let base = f.rsplit(['/', '\\']).next().unwrap_or("");
    match base.rfind('.') {
        Some(i) if i > 0 => base[i + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// isDoc.
pub fn is_doc(f: &str) -> bool {
    DOC_EXT.contains(&ext_of(f).as_str())
}

// ---------------------------------------------------------------- patterns as JavaScript reads them

const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
const LATIN1_SPACE: &str = r"\t\n\x0B\x0C\r \xA0";

/// A JS pattern (no flags but those written inline) in Rust syntax: \s, \S, \b, \d and \w as JavaScript reads them, and
/// `[\s\S]` as any character. `bytes`: for a Latin-1 string held as bytes.
fn tr(src: &str, bytes: bool) -> String {
    let sp = if bytes { LATIN1_SPACE } else { JS_SPACE };
    let c: Vec<char> = src.chars().collect();
    let mut out = String::from(if bytes { "(?-u)" } else { "" });
    let (mut i, mut class) = (0, false);
    while i < c.len() {
        if !class && c[i..].starts_with(&['[', '\\', 's', '\\', 'S', ']']) {
            out.push_str("(?s:.)");
            i += 6;
            continue;
        }
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() {
            let n = c[i + 1];
            i += 2;
            match (n, class) {
                ('s', true) => out.push_str(sp),
                ('s', false) => out.push_str(&format!("[{sp}]")),
                ('S', false) => out.push_str(&format!("[^{sp}]")),
                ('b', false) => out.push_str(if bytes { r"\b" } else { r"(?-u:\b)" }),
                ('d', true) => out.push_str("0-9"),
                ('d', false) => out.push_str("[0-9]"),
                ('w', true) => out.push_str("0-9A-Za-z_"),
                ('w', false) => out.push_str("[0-9A-Za-z_]"),
                ('/', _) => out.push('/'),
                (n, _) => {
                    out.push('\\');
                    out.push(n);
                }
            }
            continue;
        }
        if class {
            if ch == ']' {
                class = false;
            } else if ch == '[' {
                out.push('\\');
            }
        } else if ch == '[' {
            class = true;
        }
        out.push(ch);
        i += 1;
    }
    out
}

macro_rules! re {
    ($src:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        R.get_or_init(|| Regex::new(&tr($src, false)).unwrap())
    }};
}
macro_rules! bre {
    ($src:expr) => {{
        static R: OnceLock<BRegex> = OnceLock::new();
        R.get_or_init(|| BRegex::new(&tr($src, true)).unwrap())
    }};
}

/// JavaScript's whitespace (String.prototype.trim, \s).
fn js_space(c: u32) -> bool {
    matches!(c, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| js_space(c as u32))
}
fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Number(s) for the strings these patterns give (digits, a sign, a dot; anything else is NaN, "" is 0).
fn number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    let ok = t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) && t.chars().any(|c| c.is_ascii_digit());
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return parse_radix(h, 16);
    }
    if !ok {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}
fn bnumber(b: &[u8]) -> f64 {
    number(&latin1(b))
}
/// parseInt of digits already checked by the pattern.
fn parse_radix(s: &str, r: u32) -> f64 {
    if s.is_empty() {
        return f64::NAN;
    }
    let mut n = 0f64;
    for c in s.chars() {
        match c.to_digit(r) {
            Some(d) => n = n * r as f64 + d as f64,
            None => return f64::NAN,
        }
    }
    n
}
/// A Map key for a JavaScript number.
type Key = u64;
fn key(f: f64) -> Key {
    if f.is_nan() {
        u64::MAX
    } else if f == 0.0 {
        0
    } else {
        f.to_bits()
    }
}
/// `x || d` for a number.
fn or(x: f64, d: f64) -> f64 {
    if x == 0.0 || x.is_nan() {
        d
    } else {
        x
    }
}
/// String.prototype.slice(from, to) bounds for a length.
fn slice_at(len: usize, from: f64, to: f64) -> (usize, usize) {
    let at = |x: f64| -> usize {
        let x = if x.is_nan() { 0.0 } else { x.trunc() };
        if x < 0.0 {
            (len as f64 + x).max(0.0) as usize
        } else {
            x.min(len as f64) as usize
        }
    };
    let (a, b) = (at(from), at(to));
    (a, b.max(a))
}
/// String.fromCharCode's ToUint16.
fn uint16(f: f64) -> u16 {
    if !f.is_finite() {
        return 0;
    }
    f.trunc().rem_euclid(65536.0) as u16
}

/// A Map that keeps the order things were first set in.
struct Ordered<K, V> {
    keys: Vec<K>,
    map: HashMap<K, V>,
}
impl<K: std::hash::Hash + Eq + Clone, V> Ordered<K, V> {
    fn new() -> Self {
        Ordered { keys: Vec::new(), map: HashMap::new() }
    }
    fn set(&mut self, k: K, v: V) {
        if self.map.insert(k.clone(), v).is_none() {
            self.keys.push(k);
        }
    }
    fn get(&self, k: &K) -> Option<&V> {
        self.map.get(k)
    }
    fn has(&self, k: &K) -> bool {
        self.map.contains_key(k)
    }
    fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.keys.iter().map(|k| (k, &self.map[k]))
    }
}

/// `s.replace(re, fn)` for a global pattern.
fn replace_with(re: &Regex, s: &str, mut f: impl FnMut(&regex::Captures) -> String) -> String {
    re.replace_all(s, |c: &regex::Captures| f(c)).into_owned()
}
fn replace(re: &Regex, s: &str, with: &str) -> String {
    re.replace_all(s, regex::NoExpand(with)).into_owned()
}

// ---------------------------------------------------------------- zip, in memory

type Zip = Ordered<String, Vec<u8>>;

fn rd16(b: &[u8], i: usize) -> u64 {
    u16::from_le_bytes([b[i], b[i + 1]]) as u64
}
fn rd32(b: &[u8], i: usize) -> u64 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as u64
}

/// zipEntries: the entries whose names pass `want`, name -> bytes. Stored and deflated entries only.
fn zip_entries(buf: &[u8], want: impl Fn(&str) -> bool) -> R<Zip> {
    let len = buf.len();
    let mut eocd = None;
    if len >= 22 {
        let low = len.saturating_sub(65557);
        for i in (low..=len - 22).rev() {
            if rd32(buf, i) == 0x06054b50 {
                eocd = Some(i);
                break;
            }
        }
    }
    let Some(eocd) = eocd else { return doc_err("That file is damaged or isn't really the kind its name says (no zip directory).") };
    let count = rd16(buf, eocd + 10);
    let mut p = rd32(buf, eocd + 16) as usize;
    let mut out = Zip::new();
    let mut total: u64 = 0;
    let mut n = 0;
    while n < count && p + 46 <= len {
        n += 1;
        if rd32(buf, p) != 0x02014b50 {
            break;
        }
        let (method, packed, size) = (rd16(buf, p + 10), rd32(buf, p + 20), rd32(buf, p + 24));
        let (name_len, extra_len, comment_len) = (rd16(buf, p + 28) as usize, rd16(buf, p + 30) as usize, rd16(buf, p + 32) as usize);
        let local = rd32(buf, p + 42) as usize;
        let name = String::from_utf8_lossy(&buf[(p + 46).min(len)..(p + 46 + name_len).min(len)]).into_owned();
        p += 46 + name_len + extra_len + comment_len;
        if !want(&name) || name.ends_with('/') {
            continue;
        }
        if local + 30 > len || rd32(buf, local) != 0x04034b50 {
            continue;
        }
        let start = local + 30 + rd16(buf, local + 26) as usize + rd16(buf, local + 28) as usize;
        let raw = &buf[start.min(len)..(start + packed as usize).min(len)];
        if size > packed * MAX_RATIO + 1024 || total + size > MAX_UNZIPPED {
            return doc_err("That file unpacks to far more than it should, so I stopped reading it.");
        }
        let data = match method {
            0 => raw.to_vec(),
            8 => {
                let cap = (MAX_UNZIPPED - total).min(packed * MAX_RATIO + 1024) as usize;
                match miniz_oxide::inflate::decompress_to_vec_with_limit(raw, cap) {
                    Ok(d) => d,
                    Err(_) => return doc_err("Part of that file is damaged, so I couldn't read it."),
                }
            }
            _ => continue,
        };
        total += data.len() as u64;
        out.set(name, data);
    }
    Ok(out)
}

fn text_of(z: &Zip, name: &str) -> Option<String> {
    z.get(&name.to_string()).map(|b| String::from_utf8_lossy(b).into_owned())
}

// ---------------------------------------------------------------- XML to words

/// decodeEntities. Kept as UTF-16 on the way, so "&#xD83D;&#xDE00;" is one character, as in Node.
pub fn decode_entities(s: &str) -> String {
    let re = re!(r"&(#[xX][0-9a-fA-F]+|#\d+|[a-zA-Z]+);");
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let mut last = 0;
    for c in re.captures_iter(s) {
        let m = c.get(0).unwrap();
        out.extend(s[last..m.start()].encode_utf16());
        last = m.end();
        let e = &c[1];
        if let Some(num) = e.strip_prefix('#') {
            let n = match num.strip_prefix(['x', 'X']) {
                Some(h) => parse_radix(h, 16),
                None => parse_radix(num, 10),
            };
            if n > 0.0 && n < 1_114_112.0 {
                let n = n as u32;
                if n >= 0x10000 {
                    let v = n - 0x10000;
                    out.push(0xD800 + (v >> 10) as u16);
                    out.push(0xDC00 + (v & 0x3FF) as u16);
                } else {
                    out.push(n as u16);
                }
            }
            continue;
        }
        let named = match e.to_lowercase().as_str() {
            "amp" => "&",
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" => "'",
            "nbsp" => " ",
            // Bob's ENT is a plain object, so its prototype answers this one.
            "constructor" => "function Object() { [native code] }",
            _ => m.as_str(),
        };
        out.extend(named.encode_utf16());
    }
    out.extend(s[last..].encode_utf16());
    String::from_utf16_lossy(&out)
}

/// tidy.
fn tidy(s: &str) -> String {
    let s = replace(re!(r" *\t *"), s, "\t");
    let s = replace(re!(r"\n +"), &s, "\n");
    let s = replace(re!(r"[ \t]+\n"), &s, "\n");
    let s = replace(re!(r"\n{3,}"), &s, "\n\n");
    let s = replace(re!(r" {2,}"), &s, " ");
    trim(&s).to_string()
}

/// stripTags.
fn strip_tags(xml: &str) -> String {
    let s = decode_entities(&replace(re!(r"<[^>]*>"), xml, ""));
    let s = replace(re!(r" *\t *"), &s, "\t");
    replace(re!(r"\t+\n"), &s, "\n")
}

/// sortNum's number for a part name.
fn part_num(k: &str) -> f64 {
    re!(r"(\d+)\.xml$").captures(k).map(|c| or(number(&c[1]), 0.0)).unwrap_or(0.0)
}
fn sort_parts(v: &mut [String]) {
    v.sort_by(|a, b| (part_num(a) - part_num(b)).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal));
}

fn word_xml(xml: &str) -> String {
    // A table cell's paragraphs stay on one line; cells are split by tabs, rows by new lines.
    let xml = replace_with(re!(r"<w:tc\b[^>]*>([\s\S]*?)<\/w:tc>"), xml, |c| c[1].replace("</w:p>", " ") + "</w:tc>");
    let xml = xml.replace("<w:tab/>", "\t");
    let xml = replace(re!(r"<w:br[^>]*\/>|<w:cr\/>"), &xml, "\n");
    let xml = xml.replace("</w:tc>", "\t");
    let xml = replace(re!(r"\t?<\/w:tr>"), &xml, "\n");
    let xml = xml.replace("</w:p>", "\n");
    strip_tags(&replace(re!(r"<w:delText[^>]*>[\s\S]*?<\/w:delText>"), &xml, ""))
}

fn docx(z: &Zip) -> R<String> {
    let Some(body) = text_of(z, "word/document.xml") else { return doc_err("That Word file has no document inside it.") };
    let mut parts = vec![word_xml(&body)];
    for k in ["word/footnotes.xml", "word/endnotes.xml"] {
        if let Some(x) = text_of(z, k) {
            let t = tidy(&word_xml(&x));
            if !t.is_empty() {
                parts.push(format!("Notes:\n{t}"));
            }
        }
    }
    Ok(tidy(&parts.join("\n\n")))
}

fn col_num(r: &str) -> f64 {
    let mut n = 0f64;
    for c in replace(re!(r"\d+"), r, "").chars() {
        n = n * 26.0 + (c as u32 as f64 - 64.0);
    }
    n
}

/// Past this column a cell reference is read here (Node would grow an array until it ran out of memory).
const MAX_COL: f64 = 1_048_576.0;

fn xlsx(z: &Zip) -> R<String> {
    let ss = text_of(z, "xl/sharedStrings.xml").unwrap_or_default();
    let shared: Vec<String> = re!(r"<si>([\s\S]*?)<\/si>").captures_iter(&ss).map(|m| strip_tags(&replace(re!(r"<rPh[\s\S]*?<\/rPh>"), &m[1], ""))).collect();
    let book = text_of(z, "xl/workbook.xml").unwrap_or_default();
    let names: Vec<String> = re!(r#"<sheet\b[^>]*\bname="([^"]*)""#).captures_iter(&book).map(|m| decode_entities(&m[1])).collect();
    let mut sheets: Vec<String> = z.keys.iter().filter(|k| re!(r"^xl\/worksheets\/sheet\d+\.xml$").is_match(k)).cloned().collect();
    sort_parts(&mut sheets);
    let mut out = Vec::new();
    for (i, k) in sheets.iter().enumerate() {
        let xml = text_of(z, k).unwrap_or_default();
        let mut rows = Vec::new();
        for r in re!(r"<row\b[^>]*>([\s\S]*?)<\/row>").captures_iter(&xml) {
            let mut cells: Vec<String> = Vec::new();
            for c in re!(r"<c\b([^>]*?)(?:\/>|>([\s\S]*?)<\/c>)").captures_iter(&r[1]) {
                let attrs = &c[1];
                let inner = c.get(2).map_or("", |m| m.as_str());
                let t = re!(r#"\bt="([^"]+)""#).captures(attrs).map(|m| m[1].to_string()).unwrap_or_default();
                let v = re!(r"<v>([\s\S]*?)<\/v>").captures(inner).map(|m| m[1].to_string());
                let val = if t == "s" {
                    let n = v.as_deref().map_or(f64::NAN, number);
                    if n >= 0.0 && n.fract() == 0.0 && (n as usize) < shared.len() { shared[n as usize].clone() } else { String::new() }
                } else if t == "inlineStr" {
                    strip_tags(&re!(r"<is>([\s\S]*?)<\/is>").captures(inner).map(|m| m[1].to_string()).unwrap_or_default())
                } else if t == "b" {
                    if v.as_deref() == Some("1") { "TRUE" } else { "FALSE" }.to_string()
                } else if let Some(v) = &v {
                    decode_entities(v)
                } else {
                    String::new()
                };
                let col = or(col_num(&re!(r#"\br="([A-Z]+)\d+""#).captures(attrs).map(|m| m[1].to_string()).unwrap_or_default()), cells.len() as f64 + 1.0).min(MAX_COL);
                while (cells.len() as f64) < col - 1.0 {
                    cells.push(String::new());
                }
                cells.push(trim(&replace(re!(r"\s+"), &val, " ")).to_string());
            }
            while cells.last().is_some_and(String::is_empty) {
                cells.pop();
            }
            if !cells.is_empty() {
                rows.push(cells.join("\t"));
            }
        }
        let name = names.get(i).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("Sheet {}", i + 1));
        let body = if rows.is_empty() { "(empty)".to_string() } else { rows.join("\n") };
        out.push(format!("Sheet: {name}\n{body}"));
    }
    if out.is_empty() {
        return doc_err("That spreadsheet has no sheets inside it.");
    }
    Ok(tidy(&out.join("\n\n")))
}

fn drawing_text(xml: &str) -> String {
    strip_tags(&xml.replace("<a:br/>", "\n").replace("</a:p>", "\n").replace("<a:tab/>", "\t"))
}

fn pptx(z: &Zip) -> R<String> {
    let mut slides: Vec<String> = z.keys.iter().filter(|k| re!(r"^ppt\/slides\/slide\d+\.xml$").is_match(k)).cloned().collect();
    if slides.is_empty() {
        return doc_err("That presentation has no slides inside it.");
    }
    sort_parts(&mut slides);
    // /^\s*\d+\s*$/gm: JavaScript's ^ and $ see \n, \r, U+2028 and U+2029 as line ends.
    static PAGE_NUM: OnceLock<FRegex> = OnceLock::new();
    let page_num = PAGE_NUM.get_or_init(|| {
        let lt = r"[\n\r\x{2028}\x{2029}]";
        FRegex::new(&format!(r"(?:^|(?<={lt}))[{JS_SPACE}]*[0-9]+[{JS_SPACE}]*(?:$|(?={lt}))")).unwrap()
    });
    let parts: Vec<String> = slides
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let n = &re!(r"(\d+)\.xml$").captures(k).unwrap()[1];
            let nt = match text_of(z, &format!("ppt/notesSlides/notesSlide{n}.xml")) {
                Some(notes) => tidy(&page_num.replace_all(&drawing_text(&notes), "")),
                None => String::new(),
            };
            let words = tidy(&drawing_text(&text_of(z, k).unwrap_or_default()));
            format!("Slide {}\n{words}{}", i + 1, if nt.is_empty() { String::new() } else { format!("\nNotes: {nt}") })
        })
        .collect();
    Ok(tidy(&parts.join("\n\n")))
}

fn odf(z: &Zip) -> R<String> {
    let sheet_word = if text_of(z, "mimetype").unwrap_or_default().contains("spreadsheet") { "Sheet" } else { "Table" };
    let Some(xml) = text_of(z, "content.xml") else { return doc_err("That OpenDocument file has no content inside it.") };
    let mut slide = 0;
    let xml = replace(re!(r"<text:page-number\b[^>]*>[\s\S]*?<\/text:page-number>"), &xml, "");
    let xml = replace(re!(r"<presentation:notes\b[^>]*>"), &xml, "\nNotes: ");
    let xml = replace_with(re!(r"<table:table-cell\b([^>]*)>([\s\S]*?)<\/table:table-cell>"), &xml, |c| {
        // </text:p> with a <text:p after it is a space, the last one nothing: a cell stays on one line.
        let inner = &c[2];
        let last_open = re!(r"<text:p\b").find_iter(inner).last().map(|m| m.start());
        let mut s = String::new();
        let mut at = 0;
        for m in re!(r"<\/text:p>").find_iter(inner) {
            s.push_str(&inner[at..m.start()]);
            if last_open.is_some_and(|l| l >= m.end()) {
                s.push(' ');
            }
            at = m.end();
        }
        s.push_str(&inner[at..]);
        format!("<table:table-cell{}>{s}</table:table-cell>", &c[1])
    });
    let xml = replace_with(re!(r#"<text:s(?:\s+text:c="(\d+)")?\s*\/>"#), &xml, |c| " ".repeat(or(c.get(1).map_or(f64::NAN, |m| number(m.as_str())), 1.0).min(20.0) as usize));
    let xml = replace(re!(r"<text:tab\s*\/>"), &xml, "\t");
    let xml = replace(re!(r"<text:line-break\s*\/>"), &xml, "\n");
    let xml = replace_with(re!(r#"<table:table\b[^>]*table:name="([^"]*)"[^>]*>"#), &xml, |c| format!("\n{sheet_word}: {}\n", &c[1]));
    // <draw:page(?=[\s>])[^>]*>
    let xml = replace_with(re!(r"<draw:page(?:>|\s[^>]*>)"), &xml, |_| {
        slide += 1;
        format!("\nSlide {slide}\n")
    });
    let xml = replace_with(re!(r#"<table:table-cell\b[^>]*table:number-columns-repeated="(\d+)"[^>]*\/>"#), &xml, |c| "\t".repeat(number(&c[1]).min(50.0) as usize));
    let xml = replace(re!(r"<\/table:table-cell>|<table:table-cell\b[^>]*\/>"), &xml, "\t");
    let xml = xml.replace("</table:table-row>", "\n");
    let xml = replace(re!(r"<\/text:p>|<\/text:h>"), &xml, "\n");
    let lines: Vec<String> = strip_tags(&xml).split('\n').map(|l| replace(re!(r"\t+$"), l, "")).collect();
    Ok(tidy(&lines.join("\n")))
}

/// htmlText.
pub fn html_text(html: &str) -> String {
    // <(script|style|noscript|head)\b[\s\S]*?<\/\1> (gi): the closing tag is the same name, in any case.
    let open = re!(r"(?i-u:<(script|style|noscript|head))\b");
    let low = html.to_ascii_lowercase();
    let mut s = String::new();
    let (mut at, mut from) = (0, 0);
    while let Some(c) = open.captures_at(html, from) {
        let m = c.get(0).unwrap();
        let close = format!("</{}>", c[1].to_ascii_lowercase());
        match low[m.end()..].find(&close) {
            Some(e) => {
                s.push_str(&html[at..m.start()]);
                s.push(' ');
                at = m.end() + e + close.len();
                from = at;
            }
            None => from = m.start() + 1,
        }
    }
    s.push_str(&html[at..]);
    let s = replace(re!(r"\s+"), &s, " ");
    let s = replace(re!(r"(?i-u:<(?:br|hr))\b[^>]*>"), &s, "\n");
    let s = replace(re!(r"(?i-u:<\/(?:p|div|li|h[1-6]|tr|blockquote|section|article|pre)>)"), &s, "\n");
    // <t([dh])\b([^>]*)>([\s\S]*?)<\/t\1> (gi): a table cell's inner blocks are spaces, the cell ends with a tab.
    let open = re!(r"(?i-u:<t([dh]))\b[^>]*>");
    let low = s.to_ascii_lowercase();
    let mut t = String::new();
    let (mut at, mut from) = (0, 0);
    while let Some(c) = open.captures_at(&s, from) {
        let m = c.get(0).unwrap();
        let close = format!("</t{}>", c[1].to_ascii_lowercase());
        match low[m.end()..].find(&close) {
            Some(e) => {
                t.push_str(&s[at..m.start()]);
                t.push_str(&replace(re!(r"(?i-u:<\/?(?:p|div|br))\b[^>]*>"), &s[m.end()..m.end() + e], " "));
                t.push('\t');
                at = m.end() + e + close.len();
                from = at;
            }
            None => from = m.start() + 1,
        }
    }
    t.push_str(&s[at..]);
    tidy(&decode_entities(&replace(re!(r"<[^>]*>"), &t, "")))
}

/// decodeURIComponent: Err("URI malformed") on a bad % or bytes that aren't UTF-8.
fn decode_uri_component(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: u8| (c as char).to_digit(16);
            match (b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c))) {
                (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
                _ => return Err("URI malformed".into()),
            }
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "URI malformed".to_string())
}

/// path.posix.dirname.
fn posix_dirname(p: &str) -> String {
    let b = p.as_bytes();
    if b.is_empty() {
        return ".".into();
    }
    let root = b[0] == b'/';
    let mut end = None;
    let mut matched_slash = true;
    for i in (1..b.len()).rev() {
        if b[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None => if root { "/" } else { "." }.into(),
        Some(1) if root => "//".into(),
        Some(e) => p[..e].to_string(),
    }
}

/// path.posix.normalize.
fn posix_normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let abs = p.starts_with('/');
    let trailing = p.ends_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !abs {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let mut out = parts.join("/");
    if out.is_empty() && !abs {
        out = ".".into();
    }
    if !out.is_empty() && trailing {
        out.push('/');
    }
    if abs {
        format!("/{out}")
    } else {
        out
    }
}

fn epub(z: &Zip) -> R<String> {
    let container = text_of(z, "META-INF/container.xml").unwrap_or_default();
    let opf_name = re!(r#"full-path="([^"]+)""#).captures(&container).map(|c| c[1].to_string());
    let opf = opf_name.as_ref().and_then(|n| text_of(z, n)).unwrap_or_default();
    let base = opf_name.as_deref().map(posix_dirname).unwrap_or_default();
    let mut items: HashMap<Option<String>, Option<String>> = HashMap::new();
    for m in re!(r"<item\b[^>]*>").find_iter(&opf) {
        let id = re!(r#"\bid="([^"]+)""#).captures(m.as_str()).map(|c| c[1].to_string());
        let href = re!(r#"\bhref="([^"]+)""#).captures(m.as_str()).map(|c| c[1].to_string());
        items.insert(id, href);
    }
    let mut order = Vec::new();
    for c in re!(r#"<itemref\b[^>]*idref="([^"]+)""#).captures_iter(&opf) {
        if let Some(Some(h)) = items.get(&Some(c[1].to_string())) {
            let h = decode_uri_component(h).map_err(|m| DocErr { message: m, plain: false })?;
            order.push(posix_normalize(&if !base.is_empty() && base != "." { format!("{base}/{h}") } else { h }));
        }
    }
    if order.is_empty() {
        order = z.keys.iter().filter(|k| re!(r"(?i-u:\.x?html?)$").is_match(k)).cloned().collect();
    }
    let text: Vec<String> = order.iter().filter_map(|k| text_of(z, k)).map(|h| html_text(&h)).filter(|t| !t.is_empty()).collect();
    if text.is_empty() {
        return doc_err("That e-book has no readable chapters.");
    }
    Ok(text.join("\n\n"))
}

// ---------------------------------------------------------------- RTF

/// rtfText, on the file's bytes (Node reads it as Latin-1).
pub fn rtf_text(s: &[u8]) -> R<String> {
    if !bre!(r"^\s*\{\\rtf").is_match(s) {
        return doc_err("That doesn't look like a Rich Text file inside.");
    }
    // Groups that hold settings, not words: font and colour tables, pictures, hidden {\* ...} parts.
    let drop = bre!(r"^\{\\(?:\*|fonttbl|colortbl|stylesheet|info|pict|listtable|listoverridetable|rsidtbl|generator|xmlnstbl|themedata|colorschememapping|latentstyles|datastore)");
    let ctl = bre!(r"^\\([a-zA-Z]{1,32})(-?\d{1,10})? ?|^\\'([0-9a-fA-F]{2})|^\\([^a-zA-Z])");
    let mut out: Vec<u16> = Vec::new();
    let (mut depth, mut skip_at, mut uc, mut skip_chars): (i64, i64, i64, i64) = (0, -1, 1, 0);
    let mut i = 0;
    while i < s.len() {
        let ch = s[i];
        if ch == b'{' {
            if skip_at < 0 && drop.is_match(&s[i..(i + 24).min(s.len())]) {
                skip_at = depth;
            }
            depth += 1;
            i += 1;
            continue;
        }
        if ch == b'}' {
            depth -= 1;
            if skip_at >= 0 && depth <= skip_at {
                skip_at = -1;
            }
            i += 1;
            continue;
        }
        if ch == b'\\' {
            let Some(m) = ctl.captures(&s[i..]) else {
                i += 1;
                continue;
            };
            i += m.get(0).unwrap().len();
            if skip_at >= 0 {
                continue;
            }
            if let Some(h) = m.get(3) {
                if skip_chars > 0 {
                    skip_chars -= 1;
                    continue;
                }
                out.push(parse_radix(&latin1(h.as_bytes()), 16) as u16);
                continue;
            }
            if let Some(c) = m.get(4) {
                match c.as_bytes()[0] {
                    b'~' => out.push(b' ' as u16),
                    b'-' | b'*' => {}
                    b'\n' | b'\r' => out.push(b'\n' as u16),
                    o => out.push(o as u16),
                }
                continue;
            }
            let word = m.get(1).unwrap().as_bytes();
            let arg = m.get(2).map(|a| bnumber(a.as_bytes()));
            match word {
                b"par" | b"line" | b"sect" | b"page" | b"row" => out.push(b'\n' as u16),
                b"tab" | b"cell" => out.push(b'\t' as u16),
                b"uc" => uc = or(arg.unwrap_or(f64::NAN), 0.0) as i64,
                b"u" => {
                    let mut c = arg.unwrap_or(f64::NAN);
                    if c < 0.0 {
                        c += 65536.0;
                    }
                    out.push(uint16(c));
                    skip_chars = uc;
                }
                _ => {}
            }
            continue;
        }
        i += 1;
        if skip_at >= 0 || ch == b'\r' || ch == b'\n' {
            continue;
        }
        if skip_chars > 0 {
            skip_chars -= 1;
            continue;
        }
        out.push(ch as u16);
    }
    Ok(tidy(&replace(re!(r"\t+\n"), &String::from_utf16_lossy(&out), "\n")))
}

// ---------------------------------------------------------------- PDF

/// pdfString: a literal string starting at s[i] == '('; its bytes and the next index.
fn pdf_string(s: &[u8], i: usize) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    let mut depth = 1;
    let mut i = i + 1;
    while i < s.len() && depth > 0 {
        let c = s[i];
        if c == b'\\' {
            let n = s.get(i + 1).copied();
            let mapped = match n {
                Some(b'n') => Some(10),
                Some(b'r') => Some(13),
                Some(b't') => Some(9),
                Some(b'b') => Some(8),
                Some(b'f') => Some(12),
                Some(b'(') => Some(40),
                Some(b')') => Some(41),
                Some(b'\\') => Some(92),
                _ => None,
            };
            if let Some(b) = mapped {
                bytes.push(b);
                i += 2;
                continue;
            }
            if n.is_some_and(|n| (b'0'..=b'7').contains(&n)) {
                let oct: Vec<u8> = s[i + 1..(i + 4).min(s.len())].iter().copied().take_while(|c| (b'0'..=b'7').contains(c)).collect();
                bytes.push((parse_radix(&latin1(&oct), 8) as u32 & 255) as u8);
                i += 1 + oct.len();
                continue;
            }
            if n == Some(b'\r') || n == Some(b'\n') {
                i += if n == Some(b'\r') && s.get(i + 2) == Some(&b'\n') { 3 } else { 2 };
                continue;
            }
            i += 2;
            continue;
        }
        if c == b'(' {
            depth += 1;
        }
        if c == b')' {
            depth -= 1;
            if depth == 0 {
                i += 1;
                break;
            }
        }
        bytes.push(c);
        i += 1;
    }
    (bytes, i)
}

fn hex_bytes(h: &[u8]) -> Vec<u8> {
    let x: Vec<u8> = h.iter().copied().filter(u8::is_ascii_hexdigit).collect();
    x.chunks(2).map(|p| parse_radix(&format!("{}{}", p[0] as char, p.get(1).map_or('0', |&c| c as char)), 16) as u8).collect()
}

/// A ToUnicode map: code (lower-case hex) -> UTF-16 text.
type CMap = HashMap<String, Vec<u16>>;

fn cmap_of(text: &[u8]) -> CMap {
    let mut map = CMap::new();
    // Some makers write the second half of a mathematical letter without its top bits (D835 0048 for D835 DC48, an
    // italic U): read plainly, every U in the book would come out as H.
    let mend = |mut u: Vec<u16>| -> Vec<u16> {
        for i in 1..u.len() {
            if (0xD800..0xDC00).contains(&u[i - 1]) && u[i] < 0x400 {
                u[i] |= 0xDC00;
            }
        }
        u
    };
    let uni = |h: &[u8]| -> Vec<u16> { mend(hex_bytes(h).chunks_exact(2).map(|p| ((p[0] as u16) << 8) | p[1] as u16).collect()) };
    for blk in bre!(r"beginbfchar([\s\S]*?)endbfchar").captures_iter(text) {
        for m in bre!(r"(?i)<([0-9a-f]+)>\s*<([0-9a-f]+)>").captures_iter(&blk[1]) {
            map.insert(latin1(&m[1]).to_lowercase(), uni(&m[2]));
        }
    }
    for blk in bre!(r"beginbfrange([\s\S]*?)endbfrange").captures_iter(text) {
        for m in bre!(r"(?i)<([0-9a-f]+)>\s*<([0-9a-f]+)>\s*(<([0-9a-f]+)>|\[([^\]]*)\])").captures_iter(&blk[1]) {
            let lo = parse_radix(&latin1(&m[1]), 16);
            let hi = parse_radix(&latin1(&m[2]), 16).min(lo + 65535.0);
            let w = m[1].len();
            if lo >= 9007199254740992.0 {
                continue; // Node's loop never ends there.
            }
            let list: Option<Vec<Vec<u16>>> = m.get(5).map(|l| bre!(r"(?i)<([0-9a-f]+)>").captures_iter(l.as_bytes()).map(|x| uni(&x[1])).collect());
            let start = m.get(4).map_or(0.0, |s| parse_radix(&latin1(s.as_bytes()), 16));
            let mut c = lo;
            while c <= hi {
                let k = format!("{:0w$x}", c as u64, w = w);
                let v = match &list {
                    Some(l) => l.get((c - lo) as usize).cloned().unwrap_or_default(),
                    // A letter outside the first plane is two units, and the range counts up in the second.
                    None if m.get(4).is_some_and(|s| s.len() == 8) => {
                        let mut u = uni(m.get(4).expect("just seen").as_bytes());
                        u[1] = u[1].wrapping_add((c - lo) as u16);
                        u
                    }
                    None => vec![uint16(start + c - lo)],
                };
                map.insert(k, v);
                c += 1.0;
            }
        }
    }
    map
}

/// The ASCII85 filter.
fn ascii85(buf: &[u8]) -> Option<Vec<u8>> {
    let s: Vec<u8> = buf.iter().copied().filter(|&c| !js_space(c as u32)).collect();
    let s = s.strip_prefix(b"<~").unwrap_or(&s);
    let body = match s.windows(2).position(|w| w == b"~>") {
        Some(e) => &s[..e],
        None => s,
    };
    let mut out = Vec::new();
    let mut group: Vec<u64> = Vec::new();
    let word = |g: &[u64]| -> [u8; 4] {
        let n = g.iter().fold(0u64, |n, &x| n * 85 + x) as u32;
        n.to_be_bytes()
    };
    for &ch in body {
        if ch == b'z' && group.is_empty() {
            out.extend([0, 0, 0, 0]);
            continue;
        }
        let c = ch as i64 - 33;
        if !(0..=84).contains(&c) {
            return None;
        }
        group.push(c as u64);
        if group.len() == 5 {
            out.extend(word(&group));
            group.clear();
        }
    }
    if !group.is_empty() {
        let k = group.len();
        while group.len() < 5 {
            group.push(84);
        }
        out.extend(&word(&group)[..k - 1]);
    }
    Some(out)
}

struct Stream {
    num: Key,
    text: Vec<u8>,
    obj_stm: bool,
    first: f64,
}

/// The /Length a stream dictionary gives, as /\/Length\s+(\d+)(?!\s+\d+\s+R)/ reads it: a reference (`12 0 R`)
/// gives its number less the last digit, or nothing for one digit.
fn length_of(dict: &[u8]) -> f64 {
    let sp = |c: u8| js_space(c as u32);
    let mut from = 0;
    while let Some(p) = dict[from..].windows(7).position(|w| w == b"/Length") {
        let at = from + p + 7;
        from = from + p + 1;
        let mut i = at;
        while i < dict.len() && sp(dict[i]) {
            i += 1;
        }
        if i == at {
            continue;
        }
        let d0 = i;
        while i < dict.len() && dict[i].is_ascii_digit() {
            i += 1;
        }
        for k in (d0 + 1..=i).rev() {
            // (?!\s+\d+\s+R) after the k digits
            let rest = &dict[k..];
            let mut j = 0;
            let ws = |j: &mut usize| {
                let s = *j;
                while *j < rest.len() && sp(rest[*j]) {
                    *j += 1;
                }
                *j > s
            };
            let ref_follows = ws(&mut j) && {
                let s = j;
                while j < rest.len() && rest[j].is_ascii_digit() {
                    j += 1;
                }
                j > s
            } && ws(&mut j)
                && rest.get(j) == Some(&b'R');
            if !ref_follows {
                return bnumber(&dict[d0..k]);
            }
        }
    }
    f64::NAN
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// zlib.inflateSync, then again with Z_SYNC_FLUSH: a stream cut short gives what it holds; a broken one nothing.
fn inflate_pdf(data: &[u8]) -> Option<Vec<u8>> {
    use miniz_oxide::inflate::TINFLStatus;
    match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, 64 * 1024 * 1024) {
        Ok(d) => Some(d),
        Err(e) if e.status == TINFLStatus::FailedCannotMakeProgress => Some(e.output),
        Err(_) => None,
    }
}

fn pdf_streams(buf: &[u8]) -> Vec<Stream> {
    let mut out = Vec::new();
    let re = bre!(r"stream\r?\n");
    let mut last = 0;
    while let Some(m) = re.find_at(buf, last) {
        if out.len() >= 20000 {
            break;
        }
        last = m.end();
        if m.start() >= 3 && &buf[m.start() - 3..m.start()] == b"end" {
            continue;
        }
        let head = &buf[m.start().saturating_sub(600)..m.start()];
        let num = match bre!(r"\d+\s+\d+\s+obj\b").find_iter(head).last() {
            Some(o) => bnumber(&head[o.start()..o.start() + head[o.start()..].iter().take_while(|c| c.is_ascii_digit()).count()]),
            None => -1.0,
        };
        let dict: &[u8] = match head.windows(2).rposition(|w| w == b"<<") {
            Some(p) => &head[p..],
            None => &head[head.len().saturating_sub(1)..],
        };
        let start = m.end();
        let len = length_of(dict);
        let by_len = len.is_finite() && {
            let (a, b) = slice_at(buf.len(), start as f64 + len, start as f64 + len + 12.0);
            find(&buf[a..b], b"endstream", 0).is_some()
        };
        let end = if by_len {
            start + len as usize
        } else {
            match find(buf, b"endstream", start) {
                Some(e) => e,
                None => break,
            }
        };
        last = end;
        if bre!(r"\/Subtype\s*\/Image|\/FontFile|\/Length[123]\b|\/Type\s*\/XRef|\/Type\s*\/Metadata").is_match(dict) {
            continue;
        }
        let obj_stm = bre!(r"\/Type\s*\/ObjStm").is_match(dict);
        let mut data = buf[start..end].to_vec();
        if bre!(r"\/ASCII85Decode|\/A85\b").is_match(dict) {
            match ascii85(&data) {
                Some(d) => data = d,
                None => continue,
            }
        }
        if bre!(r"\/FlateDecode").is_match(dict) {
            match inflate_pdf(&data) {
                Some(d) => data = d,
                None => continue,
            }
        } else if bre!(r"\/Filter").is_match(dict) {
            let f = bre!(r"\/Filter\s*(\[[^\]]*\]|\/\w+)").find(dict).map_or(&b""[..], |m| m.as_bytes());
            if !bre!(r"^\s*\/Filter\s*\[?\s*\/(?:ASCII85Decode|A85)\s*\]?\s*$").is_match(f) {
                continue; // other filters (pictures, LZW) carry no words we can read
            }
        }
        let first = or(bre!(r"\/First\s+(\d+)").captures(dict).map_or(f64::NAN, |c| bnumber(&c[1])), 0.0);
        out.push(Stream { num: key(num), text: data, obj_stm, first });
    }
    out
}

/// A font's glyph widths: two-byte codes or one, width by code in 1/1000 em, and the default.
struct Metric {
    two: bool,
    /// Whether a code its map doesn't explain is its own letter. In a font cut down to the letters used, with codes of
    /// its own and no named encoding, it is not: "3" can stand for "P".
    plain: bool,
    w: HashMap<Key, f64>,
    dw: f64,
}

type Objects = Ordered<Key, Vec<u8>>;

struct Fonts {
    names: Ordered<Vec<u8>, Rc<CMap>>,
    metrics: HashMap<Vec<u8>, Rc<Metric>>,
    objects: Objects,
    font_map: HashMap<Key, Rc<CMap>>,
    width_map: HashMap<Key, Rc<Metric>>,
    /// Font objects named Symbol (Word's bullets come as private-use codes + 0xF000).
    symbol_fonts: HashSet<Key>,
    /// Maps made from a font's own encoding, with no ToUnicode map: never used for another font.
    own_only: HashSet<*const CMap>,
}

fn u16s(t: &str) -> Vec<u16> {
    t.encode_utf16().collect()
}

/// A font's name: /BaseFont /Name, or (some TeX makers) /BaseFont 863 0 R pointing at the name.
fn base_font(body: &[u8], objects: &Objects) -> String {
    let Some(m) = bre!(r"\/BaseFont\s*(?:\/([^\s\/<>\[\]()]+)|(\d+)\s+\d+\s+R)").captures(body) else { return String::new() };
    let name = match (m.get(1), m.get(2)) {
        (Some(n), _) => latin1(n.as_bytes()),
        (_, Some(n)) => bre!(r"^\s*\/([^\s\/<>\[\]()]+)").captures(obj(objects, bnumber(n.as_bytes()))).map(|c| latin1(&c[1])).unwrap_or_default(),
        _ => String::new(),
    };
    name.replace("#20", " ")
}

/// encodingMap: a simple font's code -> text from its /Encoding: a base encoding (named, or the dictionary's
/// /BaseEncoding; Symbol's own for a font named Symbol) with /Differences glyph names on top. None when the font says
/// nothing of the kind.
fn encoding_map(body: &[u8], base: &str, objects: &Objects, tex: bool) -> Option<CMap> {
    let e = bre!(r"\/Encoding\s*(?:\/(\w+)|(\d+)\s+\d+\s+R|<<)").captures(body);
    let mut name = String::new();
    let mut dict: Vec<u8> = Vec::new();
    if let Some(m) = &e {
        if let Some(n) = m.get(1) {
            name = latin1(n.as_bytes());
        } else if let Some(n) = m.get(2) {
            dict = obj(objects, bnumber(n.as_bytes())).to_vec();
        } else {
            let from = m.get(0).unwrap().end() - 2;
            let (mut depth, mut j) = (0, from);
            while j + 1 < body.len() {
                match &body[j..j + 2] {
                    b"<<" => {
                        depth += 1;
                        j += 1;
                    }
                    b">>" => {
                        depth -= 1;
                        j += 1;
                        if depth == 0 {
                            dict = body[from..=j].to_vec();
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
        }
    }
    if !dict.is_empty() {
        name = bre!(r"\/BaseEncoding\s*\/(\w+)").captures(&dict).map(|c| latin1(&c[1])).unwrap_or_default();
    }
    let diffs = bre!(r"\/Differences\s*\[([\s\S]*?)\]").captures(&dict).map(|c| c[1].to_vec()).unwrap_or_default();
    let mut table = pdf_glyphs::encoding(&name);
    if table.is_none() && !tex && e.is_none() && is_symbol_font(base) {
        table = pdf_glyphs::encoding("Symbol");
    }
    if table.is_none() && diffs.is_empty() {
        return None;
    }
    let mut out: CMap = table.into_iter().flatten().map(|(k, v)| (k.clone(), u16s(v))).collect();
    // Blackboard capitals keep their double-struck form even when named /R.
    let msbm = re!(r"(?i)^(?:[A-Z]{6}\+)?MSBM").is_match(base).then(|| pdf_glyphs::tex_table(base)).flatten();
    let mut code = 0f64;
    for t in bre!(r"\d+|\/[^\s\/\[\]()<>]+").find_iter(&diffs) {
        let t = t.as_bytes();
        if t[0] != b'/' {
            code = bnumber(t);
            continue;
        }
        let k = format!("{:02x}", (code as u64) & 255);
        code += 1.0;
        let glyph = latin1(&t[1..]);
        let capital = glyph.len() == 1 && glyph.as_bytes()[0].is_ascii_uppercase();
        let text = msbm.filter(|_| capital).and_then(|m| m.get(&k).cloned()).or_else(|| pdf_glyphs::glyph_text(&glyph));
        if let Some(t) = text {
            out.insert(k, u16s(&t));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Adobe Symbol and its clones (URW StandardSymL, Monotype SymbolMT): with no /Encoding they use Symbol's own.
fn is_symbol_font(base: &str) -> bool {
    re!(r"(?i)symbol|^(?:[A-Z]{6}\+)?StandardSym").is_match(base)
}

/// The family a two-byte font belongs to (LMRoman10-Regular and LMRoman12-Bold are both LMRoman).
fn font_family(body: &[u8]) -> String {
    let base = bre!(r"\/BaseFont\s*\/(?:[A-Z]{6}\+)?([^\s\/<>\[\]()]+)").captures(body).map(|c| latin1(&c[1])).unwrap_or_default();
    let base = replace(re!(r"-Identity-[HV]$"), &base, "");
    let base = replace(re!(r"(?i)\d+|[-,](?:Regular|Bold|Italic|BoldItalic|Oblique|Medium|Light|Semibold|Book|Roman)$"), &base, "");
    replace(re!(r"(?:Slant|Caps|Dunhill|Demi|Bold|Italic|Regular)"), &base, "")
}

/// Some makers write each font's ToUnicode map with only part of the glyphs it uses. Fonts of one family number their
/// glyphs the same way, so a code one member's map lacks is taken from the others, when their maps agree wherever they
/// overlap.
fn fill_from_family(objects: &Objects, font_map: &mut HashMap<Key, Rc<CMap>>) {
    let mut families: Ordered<String, Vec<Key>> = Ordered::new();
    for (num, body) in objects.iter() {
        let two = bre!(r"\/Subtype\s*\/Type0\b").is_match(body) && bre!(r"Identity-[HV]").is_match(body);
        if !two || !font_map.get(num).is_some_and(|m| !m.is_empty()) {
            continue;
        }
        let f = font_family(body);
        if f.is_empty() {
            continue;
        }
        let mut list = families.get(&f).cloned().unwrap_or_default();
        list.push(*num);
        families.set(f, list);
    }
    let agree = |a: &CMap, b: &CMap| {
        let (mut same, mut diff) = (0usize, 0usize);
        for (k, v) in a {
            match b.get(k) {
                Some(x) if x == v => same += 1,
                Some(_) => diff += 1,
                None => {}
            }
        }
        same >= 10 && diff as f64 <= same as f64 * 0.02
    };
    for (_, nums) in families.iter().filter(|(_, n)| n.len() > 1) {
        let maps: Vec<Rc<CMap>> = nums.iter().map(|n| font_map[n].clone()).collect();
        for (i, n) in nums.iter().enumerate() {
            let own = &maps[i];
            let mut add = CMap::new();
            for (j, m) in maps.iter().enumerate() {
                if j != i && agree(own, m) {
                    for (k, v) in m.iter().filter(|(k, _)| !own.contains_key(*k)) {
                        add.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
            }
            if !add.is_empty() {
                add.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
                font_map.insert(*n, Rc::new(add));
            }
        }
    }
}

/// A font's own code list (an /Encoding stream): whether its codes are two bytes long, and each code's glyph number.
fn code_list(text: &[u8]) -> Option<(bool, HashMap<u32, u32>)> {
    let first = bre!(r"begincodespacerange\s*<([0-9A-Fa-f]+)>").captures(text)?;
    let hex = |h: &[u8]| u32::from_str_radix(&latin1(h), 16).unwrap_or(0);
    let mut glyphs = HashMap::new();
    for b in bre!(r"begincidrange([\s\S]*?)endcidrange").captures_iter(text) {
        for m in bre!(r"<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>\s*(\d+)").captures_iter(&b[1]) {
            let (a, z, to) = (hex(&m[1]), hex(&m[2]), bnumber(&m[3]) as u32);
            for k in a..=z.min(a.saturating_add(65535)) {
                glyphs.insert(k, to.saturating_add(k - a));
            }
        }
    }
    for b in bre!(r"begincidchar([\s\S]*?)endcidchar").captures_iter(text) {
        for m in bre!(r"<([0-9A-Fa-f]+)>\s*(\d+)").captures_iter(&b[1]) {
            glyphs.insert(hex(&m[1]), bnumber(&m[2]) as u32);
        }
    }
    (!glyphs.is_empty()).then_some((first[1].len() > 2, glyphs))
}

/// The inside of the array that opens at `at`, nested brackets included.
fn array_inside(s: &[u8], at: usize) -> &[u8] {
    let mut depth = 0;
    for (i, c) in s.iter().enumerate().skip(at) {
        match c {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return &s[at + 1..i];
                }
            }
            _ => {}
        }
    }
    s.get(at + 1..).unwrap_or(&[])
}

fn obj(objects: &Objects, n: f64) -> &[u8] {
    objects.get(&key(n)).map_or(&[][..], |v| v.as_slice())
}

/// fontMaps: which font map and widths each font name (/F1, /T1_0 ...) uses.
fn font_maps(buf: &[u8], streams: &[Stream]) -> Fonts {
    let mut by_num: HashMap<Key, &[u8]> = HashMap::new();
    for s in streams {
        by_num.insert(s.num, &s.text);
    }
    let mut objects = Objects::new();
    for m in bre!(r"(\d+)\s+\d+\s+obj\b([\s\S]*?)endobj").captures_iter(buf) {
        let body = &m[2];
        let cut = bre!(r"\bstream\r?\n").find(body).map_or(body.len(), |s| s.start());
        objects.set(key(bnumber(&m[1])), body[..cut].to_vec());
    }
    // Objects packed inside object streams: a list of "number offset" pairs, then the objects.
    for st in streams.iter().filter(|s| s.obj_stm) {
        let (a, b) = slice_at(st.text.len(), 0.0, st.first);
        let head = latin1(&st.text[a..b]);
        let pairs = split_space_numbers(&head);
        let mut i = 0;
        while i + 1 < pairs.len() {
            let from = st.first + pairs[i + 1];
            let to = if i + 3 < pairs.len() { st.first + pairs[i + 3] } else { st.text.len() as f64 };
            if !objects.has(&key(pairs[i])) {
                let (a, b) = slice_at(st.text.len(), from, to);
                objects.set(key(pairs[i]), st.text[a..b].to_vec());
            }
            i += 2;
        }
    }
    let font = bre!(r"\/Type\s*\/Font\b");
    let mut font_map: HashMap<Key, Rc<CMap>> = HashMap::new();
    let mut symbol_fonts: HashSet<Key> = HashSet::new();
    let mut own_only: HashSet<*const CMap> = HashSet::new();
    let mut own_codes: HashSet<Key> = HashSet::new();
    for (num, body) in objects.iter() {
        if !font.is_match(body) {
            continue;
        }
        let own = bre!(r"\/ToUnicode\s+(\d+)\s+\d+\s+R").captures(body).and_then(|tu| by_num.get(&key(bnumber(&tu[1]))).map(|t| cmap_of(t)));
        let type0 = bre!(r"\/Subtype\s*\/Type0\b").is_match(body);
        let base = base_font(body, &objects);
        let own = if type0 && own.as_ref().is_none_or(HashMap::is_empty) { adobe_order(&base).or(own) } else { own };
        if is_symbol_font(&base) {
            symbol_fonts.insert(*num);
        }
        // TeX's own layout first, then the font's /Encoding, and a ToUnicode map, when there is one, has the last word.
        let tex = if type0 { None } else { pdf_glyphs::tex_table(&base) };
        let named = if type0 { None } else { encoding_map(body, &base, &objects, tex.is_some()) };
        if tex.is_none() && named.is_none() {
            if own.as_ref().is_some_and(|m| !ascii_codes(m)) && (base.is_empty() || re!(r"^[A-Z]{6}\+").is_match(&base)) {
                own_codes.insert(*num);
            }
            if let Some(own) = own {
                font_map.insert(*num, Rc::new(own));
            }
            continue;
        }
        let mut m: CMap = tex.into_iter().flatten().map(|(k, v)| (k.clone(), u16s(v))).collect();
        m.extend(named.unwrap_or_default());
        let alone = own.is_none();
        m.extend(own.unwrap_or_default());
        let m = Rc::new(m);
        if alone {
            own_only.insert(Rc::as_ptr(&m));
        }
        font_map.insert(*num, m);
    }
    fill_from_family(&objects, &mut font_map);
    // Glyph widths: a word set in pieces is moved along with Td, and only the widths say whether the move is a real
    // space or just the next piece of the same word.
    let arr_of = |body: &[u8], w_key: bool| -> Option<Vec<u8>> {
        // The whole array, nested brackets included: a two-byte font's /W is "[3 [500 600] 10 [...]]".
        let re = if w_key { bre!(r"\/W\s*(\[|(\d+)\s+\d+\s+R)") } else { bre!(r"\/Widths\s*(\[|(\d+)\s+\d+\s+R)") };
        let m = re.captures(body)?;
        let Some(n) = m.get(2) else { return Some(array_inside(body, m.get(0).unwrap().end() - 1).to_vec()) };
        let o = obj(&objects, bnumber(n.as_bytes()));
        Some(o.iter().position(|c| *c == b'[').map(|at| array_inside(o, at).to_vec()).unwrap_or_default())
    };
    let nums = |raw: &[u8]| -> Vec<Vec<u8>> { bre!(r"\[|\]|-?\d*\.?\d+").find_iter(raw).map(|m| m.as_bytes().to_vec()).collect() };
    let tok_num = |t: Option<&Vec<u8>>| t.map_or(f64::NAN, |t| bnumber(t));
    let mut width_map: HashMap<Key, Rc<Metric>> = HashMap::new();
    for (num, body) in objects.iter() {
        if !font.is_match(body) {
            continue;
        }
        let mut w: HashMap<Key, f64> = HashMap::new();
        if bre!(r"\/Subtype\s*\/Type0\b").is_match(body) {
            let dn = bre!(r"\/DescendantFonts\s*(?:\[\s*(\d+)\s+\d+\s+R|(\d+)\s+\d+\s+R)").captures(body);
            let mut d: &[u8] = match &dn {
                Some(c) => obj(&objects, bnumber(c.get(1).or(c.get(2)).unwrap().as_bytes())),
                None => &[],
            };
            if dn.as_ref().is_some_and(|c| c.get(2).is_some()) && !bre!(r"\/W\b").is_match(d) {
                if let Some(inner) = bre!(r"(\d+)\s+\d+\s+R").captures(d) {
                    d = obj(&objects, bnumber(&inner[1]));
                }
            }
            let raw = arr_of(d, true).unwrap_or_default();
            let toks = nums(&raw);
            let mut i = 0;
            while i < toks.len() {
                let c = tok_num(toks.get(i));
                i += 1;
                if toks.get(i).is_some_and(|t| t == b"[") {
                    i += 1;
                    let mut k = c;
                    while i < toks.len() && toks[i] != b"]" {
                        w.insert(key(k), tok_num(toks.get(i)));
                        k += 1.0;
                        i += 1;
                    }
                    i += 1;
                } else {
                    let c2 = tok_num(toks.get(i));
                    i += 1;
                    let v = tok_num(toks.get(i));
                    i += 1;
                    let mut k = c;
                    while k <= c2 && k - c < 65536.0 {
                        w.insert(key(k), v);
                        k += 1.0;
                    }
                }
            }
            let dw = or(bre!(r"\/DW\s+(\d+)").captures(d).map_or(f64::NAN, |c| bnumber(&c[1])), 1000.0);
            // A font can bring its own code list: which codes there are, how long, and the glyph each stands for.
            let list = bre!(r"\/Encoding\s+(\d+)\s+\d+\s+R").captures(body).and_then(|c| by_num.get(&key(bnumber(&c[1])))).and_then(|t| code_list(t));
            let (two, w) = match list {
                Some((two, glyphs)) => (two, glyphs.iter().filter_map(|(code, glyph)| w.get(&key(*glyph as f64)).map(|v| (key(*code as f64), *v))).collect()),
                None => (true, w),
            };
            width_map.insert(*num, Rc::new(Metric { two, plain: false, w, dw }));
        } else {
            let first = bre!(r"\/FirstChar\s+(\d+)").captures(body).map_or(f64::NAN, |c| bnumber(&c[1]));
            let Some(raw) = arr_of(body, false) else { continue };
            if !first.is_finite() {
                continue;
            }
            for (i, v) in bre!(r"-?\d*\.?\d+").find_iter(&raw).enumerate() {
                w.insert(key(first + i as f64), bnumber(v.as_bytes()));
            }
            let dw = or(bre!(r"\/MissingWidth\s+(\d+)").captures(body).map_or(f64::NAN, |c| bnumber(&c[1])), 500.0);
            width_map.insert(*num, Rc::new(Metric { two: false, plain: !own_codes.contains(num), w, dw }));
        }
    }
    let mut names: Ordered<Vec<u8>, Rc<CMap>> = Ordered::new();
    let mut metrics: HashMap<Vec<u8>, Rc<Metric>> = HashMap::new();
    let mut add_dict = |d: &[u8]| {
        for m in bre!(r"\/([^\s/<>\[\]()]+)\s+(\d+)\s+\d+\s+R").captures_iter(d) {
            let k = key(bnumber(&m[2]));
            let name = m[1].to_vec();
            if let Some(c) = font_map.get(&k) {
                if !names.has(&name) {
                    names.set(name.clone(), c.clone());
                }
            }
            if let Some(w) = width_map.get(&k) {
                metrics.entry(name).or_insert_with(|| w.clone());
            }
        }
    };
    for (_, body) in objects.iter() {
        for m in bre!(r"\/Font\s*<<([\s\S]*?)>>").captures_iter(body) {
            add_dict(&m[1]);
        }
        for m in bre!(r"\/Font\s+(\d+)\s+\d+\s+R").captures_iter(body) {
            add_dict(obj(&objects, bnumber(&m[1])));
        }
    }
    Fonts { names, metrics, objects, font_map, width_map, symbol_fonts, own_only }
}

/// `text.trim().split(/\s+/).map(Number)`.
fn split_space_numbers(head: &str) -> Vec<f64> {
    let t = trim(head);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_space = false;
    for c in t.chars() {
        if js_space(c as u32) {
            if !in_space {
                out.push(number(&cur));
                cur.clear();
            }
            in_space = true;
        } else {
            in_space = false;
            cur.push(c);
        }
    }
    out.push(number(&cur));
    out
}

/// A page's own fonts: name -> font object.
type PageFonts = Rc<HashMap<Vec<u8>, Key>>;

/// The font names in a page's (or its parent's) /Resources, else what it inherits.
fn fonts_of(body: &[u8], objects: &Objects, inherited: &Option<PageFonts>) -> Option<PageFonts> {
    let Some(r) = bre!(r"\/Resources\s*(?:(\d+)\s+\d+\s+R|<<)").captures(body) else { return inherited.clone() };
    let res = match r.get(1) {
        Some(n) => obj(objects, bnumber(n.as_bytes())),
        None => &body[r.get(0).unwrap().start()..],
    };
    let Some(f) = bre!(r"\/Font\s*(?:<<([\s\S]*?)>>|(\d+)\s+\d+\s+R)").captures(res) else { return inherited.clone() };
    let d: &[u8] = match (f.get(1), f.get(2)) {
        (Some(d), _) => d.as_bytes(),
        (_, Some(n)) => obj(objects, bnumber(n.as_bytes())),
        _ => &[],
    };
    let map: HashMap<Vec<u8>, Key> = bre!(r"\/([^\s\/<>\[\]()]+)\s+(\d+)\s+\d+\s+R").captures_iter(d).map(|m| (m[1].to_vec(), key(bnumber(&m[2])))).collect();
    if map.is_empty() { inherited.clone() } else { Some(Rc::new(map)) }
}

/// What a page can draw with Do (pictures, and pieces of page kept apart), by name.
type Drawings = HashMap<Vec<u8>, Key>;

/// A page: what it draws, its fonts, and its drawings.
type PageStream = (Vec<u8>, Option<PageFonts>, Drawings);

fn drawings_of(body: &[u8], objects: &Objects, inherited: &Drawings) -> Drawings {
    let Some(r) = bre!(r"\/Resources\s*(?:(\d+)\s+\d+\s+R|<<)").captures(body) else { return inherited.clone() };
    let res = match r.get(1) {
        Some(n) => obj(objects, bnumber(n.as_bytes())),
        None => &body[r.get(0).unwrap().start()..],
    };
    let Some(x) = bre!(r"\/XObject\s*(?:<<([\s\S]*?)>>|(\d+)\s+\d+\s+R)").captures(res) else { return inherited.clone() };
    let d: &[u8] = match (x.get(1), x.get(2)) {
        (Some(d), _) => d.as_bytes(),
        (_, Some(n)) => obj(objects, bnumber(n.as_bytes())),
        _ => &[],
    };
    bre!(r"\/([^\s\/<>\[\]()]+)\s+(\d+)\s+\d+\s+R").captures_iter(d).map(|m| (m[1].to_vec(), key(bnumber(&m[2])))).collect()
}

/// A page with the pieces of page it draws by name (/Fm1 Do) written out in their place, as they would be drawn. The
/// fonts of such a piece go by its own names, so they are renamed. Pictures stay as they are.
fn written_out(page: PageStream, objects: &Objects, by_num: &HashMap<Key, &[u8]>, depth: u32, left: &mut usize) -> PageStream {
    let (st, fonts, drawings) = page;
    let is_form = |n: &[u8]| drawings.get(n).filter(|k| objects.get(k).is_some_and(|b| bre!(r"\/Subtype\s*\/Form\b").is_match(b)) && by_num.contains_key(*k)).copied();
    if depth > 5 || !drawings.keys().any(|n| is_form(n).is_some()) {
        return (st, fonts, drawings);
    }
    let mut all_fonts: HashMap<Vec<u8>, Key> = fonts.as_ref().map(|f| (**f).clone()).unwrap_or_default();
    let mut all_drawings = drawings.clone();
    let mut out: Vec<u8> = Vec::with_capacity(st.len());
    let mut last = 0;
    for m in bre!(r"\/([^\s\/<>\[\]()]+)\s+Do\b").captures_iter(&st) {
        let whole = m.get(0).expect("the match");
        let Some(k) = is_form(&m[1]) else { continue };
        let inner = by_num[&k];
        if inner.len() > *left {
            continue;
        }
        *left -= inner.len();
        let body = objects.get(&k).map_or(&[][..], |b| b.as_slice());
        let (text, f, d) = written_out((inner.to_vec(), fonts_of(body, objects, &fonts), drawings_of(body, objects, &drawings)), objects, by_num, depth + 1, left);
        let tag = [&m[1], b"~"].concat();
        let named = bre!(r"\/([^\s\/<>\[\]()]+)(\s+-?[\d.]+\s+Tf\b|\s+Do\b)").replace_all(&text, |c: &regex::bytes::Captures| [b"/", &tag[..], &c[1], &c[2]].concat());
        for (n, v) in f.iter().flat_map(|f| f.iter()) {
            all_fonts.insert([&tag[..], n].concat(), *v);
        }
        for (n, v) in d {
            all_drawings.insert([&tag[..], &n].concat(), v);
        }
        let place = bre!(r"\/Matrix\s*\[([^\]]*)\]").captures(body).map(|c| c[1].to_vec()).unwrap_or_else(|| b"1 0 0 1 0 0".to_vec());
        out.extend_from_slice(&st[last..whole.start()]);
        out.extend_from_slice(b"\nq ");
        out.extend_from_slice(&place);
        out.extend_from_slice(b" cm\n");
        out.extend_from_slice(&named);
        out.extend_from_slice(b"\nQ\n");
        last = whole.end();
    }
    out.extend_from_slice(&st[last..]);
    (out, if all_fonts.is_empty() { fonts } else { Some(Rc::new(all_fonts)) }, all_drawings)
}

/// pageOrder: the page streams in the page tree's reading order, each with its own fonts (the same name, /F3, can be a
/// different font on another page); file order, with no page fonts, when the tree can't be followed.
fn page_order(objects: &Objects, streams: &[Stream]) -> Vec<PageStream> {
    let mut by_num: HashMap<Key, &[u8]> = HashMap::new();
    for s in streams {
        by_num.insert(s.num, &s.text);
    }
    let file_order: Vec<PageStream> = streams.iter().map(|s| (s.text.clone(), None, Drawings::new())).collect();
    let refs = |s: &[u8]| -> Vec<f64> { bre!(r"(\d+)\s+\d+\s+R").captures_iter(s).map(|m| bnumber(&m[1])).collect() };
    let catalog = bre!(r"\/Type\s*\/Catalog\b[\s\S]*?\/Pages\s+(\d+)\s+\d+\s+R|\/Pages\s+(\d+)\s+\d+\s+R[\s\S]*?\/Type\s*\/Catalog\b");
    let root = objects.iter().filter_map(|(_, b)| catalog.captures(b).map(|c| bnumber(c.get(1).or(c.get(2)).unwrap().as_bytes()))).last();
    let Some(root) = root else { return file_order };
    let mut out: Vec<PageStream> = Vec::new();
    let mut seen: HashSet<Key> = HashSet::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(n: f64, depth: u32, inherited: &Option<PageFonts>, drawn: &Drawings, objects: &Objects, by_num: &HashMap<Key, &[u8]>, refs: &dyn Fn(&[u8]) -> Vec<f64>, seen: &mut HashSet<Key>, out: &mut Vec<PageStream>) {
        if seen.contains(&key(n)) || depth > 64 || out.len() > 20000 {
            return;
        }
        seen.insert(key(n));
        let body = obj(objects, n);
        if bre!(r"\/Type\s*\/Pages\b").is_match(body) {
            let kids = bre!(r"\/Kids\s*\[([^\]]*)\]").captures(body).map(|c| c[1].to_vec()).unwrap_or_default();
            let fonts = fonts_of(body, objects, inherited);
            let mine = drawings_of(body, objects, drawn);
            for k in refs(&kids) {
                walk(k, depth + 1, &fonts, &mine, objects, by_num, refs, seen, out);
            }
            return;
        }
        if !bre!(r"\/Type\s*\/Page\b").is_match(body) {
            return;
        }
        let c = bre!(r"\/Contents\s*(\[[^\]]*\]|\d+\s+\d+\s+R)").captures(body).map(|c| c[1].to_vec()).unwrap_or_default();
        let mut list = refs(&c);
        if list.len() == 1 && !by_num.contains_key(&key(list[0])) {
            let inner = bre!(r"\[([^\]]*)\]").captures(obj(objects, list[0])).map(|c| c[1].to_vec()).unwrap_or_default();
            list = refs(&inner);
        }
        let parts: Vec<&[u8]> = list.iter().filter_map(|k| by_num.get(&key(*k)).copied()).collect();
        // An empty page counts too, so the pages after it keep their numbers.
        out.push((parts.join(&b'\n'), fonts_of(body, objects, inherited), drawings_of(body, objects, drawn)));
    }
    walk(root, 0, &None, &Drawings::new(), objects, &by_num, &refs, &mut seen, &mut out);
    if out.iter().any(|(x, ..)| bre!(r"\bBT\b").is_match(x)) {
        out
    } else {
        file_order
    }
}

/// pdfText: the words of a PDF, or why there are none.
pub fn pdf_text(buf: &[u8]) -> R<String> {
    let text = tidy(&pdf_pages(buf)?.join("\n\n"));
    let letters = re!(r#"[\p{L}\p{N}\s.,;:!?'"()-]"#).find_iter(&text).count();
    if !re!(r"[\p{L}\p{N}]{2,}").is_match(&text) {
        return doc_err("I found no words in that PDF. It's probably a scan (pictures of pages): attach a page as a picture and an eyes brain can read it.");
    }
    let len = text.encode_utf16().count();
    if len >= 20 && (letters as f64) / (len as f64) < 0.7 {
        return doc_err(format!("That PDF keeps its words in a way I can't untangle without help. {OFFICE_HINT}"));
    }
    Ok(text)
}

/// The UTF-16 text of a PDF string through a font map (decode).
fn decode(bytes: &[u8], hex: bool, cmap: &CMap, widths: &mut HashMap<*const CMap, Vec<usize>>) -> Vec<u16> {
    if !cmap.is_empty() {
        let lens = widths.entry(cmap as *const CMap).or_insert_with(|| {
            let mut l: Vec<usize> = cmap.keys().map(String::len).collect::<HashSet<_>>().into_iter().collect();
            l.sort_by(|a, b| b.cmp(a));
            l
        });
        let h: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut out = Vec::new();
        let (mut i, mut hit) = (0, 0);
        while i < h.len() {
            let mut done = false;
            for &w in lens.iter() {
                if let Some(v) = cmap.get(&h[i..(i + w).min(h.len())]) {
                    out.extend(v);
                    i += w;
                    hit += 1;
                    done = true;
                    break;
                }
            }
            if !done {
                if !hex {
                    out.push(parse_radix(&h[i..(i + 2).min(h.len())], 16) as u16);
                }
                i += 2;
            }
        }
        if hit > 0 || !hex {
            return out;
        }
    }
    bytes.iter().map(|&b| b as u16).collect()
}

/// `decode`, with a mark for each letter the font's own map doesn't explain, where `decode` leaves nothing at all or
/// the bare code. Neither is what the page shows. `two`: the font's codes are two bytes long. `plain`: a code its map
/// doesn't explain is its own letter.
fn decode_marked(bytes: &[u8], two: bool, plain: bool, cmap: &CMap, widths: &mut HashMap<*const CMap, Vec<usize>>) -> Vec<u16> {
    if two || (!cmap.is_empty() && cmap.keys().all(|k| k.len() == 4)) {
        return bytes.chunks(2).flat_map(|c| cmap.get(&c.iter().map(|b| format!("{b:02x}")).collect::<String>()).cloned().unwrap_or_else(|| vec![LOST as u16])).collect();
    }
    // Two-byte codes in a font that doesn't say so: every other byte is 0, which a TeX map would read as a capital gamma.
    if bytes.len() > 1 && bytes.len() % 2 == 0 && bytes.iter().step_by(2).all(|b| *b == 0) && cmap.keys().all(|k| k.len() == 2) && cmap.get("00").is_none_or(|v| *v == [0x393]) {
        return vec![LOST as u16; bytes.len() / 2];
    }
    if !plain && cmap.keys().all(|k| k.len() == 2) {
        return bytes.iter().flat_map(|b| cmap.get(&format!("{b:02x}")).cloned().unwrap_or_else(|| vec![if *b == b' ' { 32 } else { LOST as u16 }])).collect();
    }
    // A one-byte font's map may hold only its unusual letters, so the bare code is the rest's letter. As for a PDF
    // string in brackets, so for one written as hex: `decode` drops those there, and "2ρ" lost its 2 with no mark.
    decode(bytes, false, cmap, widths).into_iter().map(|c| if c < 32 && !matches!(c, 9 | 10 | 13) { LOST as u16 } else { c }).collect()
}

/// Whether a font's own map shows it numbers its letters as ASCII does: enough of them, and none that differs.
fn ascii_codes(map: &CMap) -> bool {
    let known: Vec<bool> = (0x21u16..0x7f).filter_map(|c| map.get(&format!("{c:02x}")).map(|v| *v == [c])).collect();
    known.len() >= 5 && known.into_iter().all(|same| same)
}

/// The letters of Adobe's own two-byte Latin fonts ("... Pro", "... Std") when the file leaves their map empty: glyph 1
/// is the space, and the 94 after it follow ASCII. Any other glyph of theirs stays unknown.
fn adobe_order(base: &str) -> Option<CMap> {
    ["Pro-", "Std-"].iter().any(|p| base.contains(p)).then(|| (1u16..=95).map(|g| (format!("{g:04x}"), vec![g + 31])).collect())
}

/// What a show string reads as, tidied: control codes left over from an unmapped font never reach the text, ligatures
/// read as their letters, and Word's private-use bullets as bullets (in a Symbol font, as Symbol's glyph).
fn clean_show(s: &[u16], symbol: bool) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    for &c in s {
        let lig = match c {
            0..=8 | 0x0B..=0x1F => continue,
            0xFB00 => "ff",
            0xFB01 => "fi",
            0xFB02 => "fl",
            0xFB03 => "ffi",
            0xFB04 => "ffl",
            0xFB05 | 0xFB06 => "st",
            _ => pdf_glyphs::private_use(c, symbol).unwrap_or(""),
        };
        if lig.is_empty() {
            out.push(c);
        } else {
            out.extend(lig.encode_utf16());
        }
    }
    out
}

/// `[...str].length`: code points, a lone half of a pair counted as one.
fn code_points(u: &[u16]) -> usize {
    char::decode_utf16(u.iter().copied()).count()
}

/// pdfPages: the words of each page of a PDF, in order (pages with no words left out).
pub fn pdf_pages(buf: &[u8]) -> R<Vec<String>> {
    if find(&buf[..buf.len().min(1024)], b"%PDF", 0).is_none() {
        return doc_err("That doesn't look like a PDF inside.");
    }
    if bre!(r"\/Encrypt\s").is_match(&buf[buf.len().saturating_sub(4096)..]) {
        return doc_err(format!("That PDF is locked (encrypted), so I can't read its words. {OFFICE_HINT}"));
    }
    let streams = pdf_streams(buf);
    let Fonts { names, metrics, objects, font_map, width_map, symbol_fonts, own_only } = font_maps(buf, &streams);
    // For a font we couldn't place: every map in the file, first one wins.
    let mut merged = CMap::new();
    for (_, c) in names.iter().filter(|(_, c)| !own_only.contains(&Rc::as_ptr(c))) {
        for (k, v) in c.iter() {
            merged.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    let merged = Rc::new(merged);
    let mut widths_of: HashMap<*const CMap, Vec<usize>> = HashMap::new();
    let tok = bre!(r#"\((?:[^()\\]|\\[\s\S]|\((?:[^()\\]|\\[\s\S])*\))*\)|<[0-9a-fA-F\s]*>|\[|\]|-?\d*\.?\d+|\/[^\s/<>\[\]()]+|[A-Za-z*'"]+"#);
    let mut pages = Vec::new();
    let plain = Rc::new(CMap::new());
    for (st, here, _) in page_order(&objects, &streams) {
        if !bre!(r"\bBT\b").is_match(&st) || !bre!(r#"T[Jj*'"]"#).is_match(&st) {
            continue;
        }
        let mut out: Vec<u16> = Vec::new();
        let mut arr: Option<Vec<Vec<u16>>> = None;
        let mut nums: Vec<f64> = Vec::new();
        let mut pend: Vec<u16> = Vec::new();
        let mut font = merged.clone();
        let mut last_name: Vec<u8> = Vec::new();
        let mut symbol = false;
        // How far the text shown since the line start has moved, in text space: glyph widths when the font has them,
        // else a guess of half an em a letter. A Td on the same line is a space only when it leaves a real gap.
        let (mut size, mut cs, mut run_w, mut pend_w, mut guess) = (1f64, 0f64, 0f64, 0f64, false);
        let mut met: Option<Rc<Metric>> = None;
        // Where the line is: a small move up or down, or a new text block on the same baseline, is the same line.
        let (mut scale, mut line_x, mut line_y, mut base_y, mut brk, mut end_x) = (1f64, 0f64, 0f64, None::<f64>, false, 0f64);
        let ends_space = |o: &[u16]| o.last().is_some_and(|&c| js_space(c as u32));
        // A gap of most of an em along the line (a table's next column) is a space too, whatever the font's guess.
        let cell = |o: &mut Vec<u16>| {
            if !o.is_empty() && o.last() != Some(&10) && !ends_space(o) {
                o.push(32);
            }
        };
        let ends_nl = |o: &[u16]| o.last() == Some(&10);
        for m in tok.find_iter(&st) {
            let t = m.as_bytes();
            let near = |y: f64, base_y: Option<f64>, size: f64, scale: f64| base_y.is_some_and(|b| (y - b).abs() < 0.45 * size * scale);
            let width_of = |b: &[u8], s: &[u16], met: &Option<Rc<Metric>>, guess: &mut bool, size: f64, cs: f64| -> f64 {
                let Some(met) = met else {
                    *guess = true;
                    let n = code_points(s) as f64;
                    return n * 0.5 * size + n * cs;
                };
                let (mut w, mut n) = (0f64, 0f64);
                let mut i = 0;
                while i < b.len() {
                    let code = if met.two { ((b[i] as u32) << 8) | b.get(i + 1).copied().unwrap_or(0) as u32 } else { b[i] as u32 };
                    w += met.w.get(&key(code as f64)).copied().unwrap_or(met.dw);
                    n += 1.0;
                    i += if met.two { 2 } else { 1 };
                }
                (w / 1000.0) * size + n * cs
            };
            if t[0] == b'(' || (t[0] == b'<' && t.get(1) != Some(&b'<')) {
                let (b, hex) = if t[0] == b'(' { (pdf_string(t, 0).0, false) } else { (hex_bytes(&t[1..t.len() - 1]), true) };
                let s = clean_show(&decode(&b, hex, &font, &mut widths_of), symbol);
                let w = width_of(&b, &s, &met, &mut guess, size, cs);
                match &mut arr {
                    Some(a) => {
                        a.push(s);
                        pend_w += w;
                    }
                    None => {
                        pend = s;
                        pend_w = w;
                    }
                }
                nums.clear();
                continue;
            }
            if t == b"[" {
                arr = Some(Vec::new());
                pend_w = 0.0;
                continue;
            }
            if t == b"]" {
                pend = arr.take().map(|a| a.concat()).unwrap_or_default();
                continue;
            }
            if t[0] == b'/' {
                last_name = t[1..].to_vec();
                continue;
            }
            if t[0] == b'-' || t[0] == b'.' || t[0].is_ascii_digit() {
                let n = bnumber(t);
                match &mut arr {
                    Some(a) => {
                        if n < -180.0 {
                            a.push(vec![32]);
                        }
                        pend_w -= (n / 1000.0) * size;
                    }
                    None => nums.push(n),
                }
                continue;
            }
            let last_num = |nums: &[f64], back: usize| -> Option<f64> { nums.len().checked_sub(back).map(|i| nums[i]) };
            match t {
                b"Tf" => {
                    // A font of this page without a map is read as plain bytes, not with another font's map.
                    let own = here.as_ref().and_then(|h| h.get(&last_name));
                    symbol = own.is_some_and(|n| symbol_fonts.contains(n));
                    font = match own {
                        Some(n) => font_map.get(n).cloned().unwrap_or_else(|| plain.clone()),
                        None => names.get(&last_name).cloned().unwrap_or_else(|| merged.clone()),
                    };
                    met = match own {
                        Some(n) => width_map.get(n).cloned(),
                        None => metrics.get(&last_name).cloned(),
                    };
                    size = or(or(last_num(&nums, 1).unwrap_or(f64::NAN), size).abs(), 1.0);
                    nums.clear();
                    continue;
                }
                b"Tc" => {
                    cs = or(last_num(&nums, 1).unwrap_or(f64::NAN), 0.0);
                    nums.clear();
                    continue;
                }
                b"BT" => {
                    scale = 1.0;
                    line_x = 0.0;
                    line_y = 0.0;
                    nums.clear();
                    continue;
                }
                b"Tj" | b"TJ" => {
                    if brk {
                        if !out.is_empty() && !ends_nl(&out) {
                            out.push(10);
                        }
                        base_y = Some(line_y);
                        brk = false;
                    }
                    if base_y.is_none() {
                        base_y = Some(line_y);
                    }
                    out.append(&mut pend);
                    run_w += pend_w;
                    pend_w = 0.0;
                }
                b"'" | b"\"" => {
                    out.push(10);
                    out.append(&mut pend);
                    run_w = pend_w;
                    pend_w = 0.0;
                }
                b"T*" => {
                    out.push(10);
                    run_w = 0.0;
                }
                b"Td" | b"TD" => {
                    let ty = or(last_num(&nums, 1).unwrap_or(f64::NAN), 0.0);
                    let tx = or(last_num(&nums, 2).unwrap_or(f64::NAN), 0.0);
                    let gap = tx - run_w;
                    let at_block = brk;
                    line_x += tx * scale;
                    line_y += ty * scale;
                    let room = (if guess && met.is_none() { 0.3 } else { 0.15 }) * size;
                    let is_near = near(line_y, base_y, size, scale);
                    if (ty != 0.0 && !ty.is_nan() && !is_near) || (brk && !is_near) {
                        if !out.is_empty() && !ends_nl(&out) {
                            out.push(10);
                        }
                        base_y = Some(line_y);
                        brk = false;
                    } else if at_block {
                        if line_x - end_x > 0.8 * size * scale {
                            cell(&mut out);
                        } else if !out.is_empty() && !ends_space(&out) && line_x - end_x > room * scale {
                            out.push(32);
                        }
                        brk = false;
                    } else if tx > 0.0 && gap > 0.8 * size {
                        cell(&mut out);
                    } else if !ends_space(&out) && !out.is_empty() && tx > 0.0 && gap > room {
                        out.push(32);
                    }
                    run_w = 0.0;
                    guess = false;
                }
                b"Tm" => {
                    let six = &nums[nums.len().saturating_sub(6)..];
                    let (d, e, f) = (six.get(3).copied(), six.get(4).copied(), six.get(5).copied());
                    let was = if brk { end_x } else { line_x + run_w * scale };
                    scale = or(d.map_or(f64::NAN, f64::abs), 1.0);
                    line_x = or(e.unwrap_or(f64::NAN), 0.0);
                    line_y = or(f.unwrap_or(f64::NAN), 0.0);
                    if !near(line_y, base_y, size, scale) {
                        if !out.is_empty() && !ends_nl(&out) {
                            out.push(10);
                        }
                        base_y = Some(line_y);
                    } else if line_x - was > 0.8 * size * scale {
                        cell(&mut out);
                    } else if !out.is_empty() && !ends_space(&out) && line_x - was > (if guess && met.is_none() { 0.3 } else { 0.15 }) * size * scale {
                        out.push(32);
                    }
                    brk = false;
                    run_w = 0.0;
                }
                b"ET" => {
                    if !out.is_empty() && !ends_nl(&out) {
                        brk = true;
                        end_x = line_x + run_w * scale;
                    }
                    run_w = 0.0;
                }
                _ => {}
            }
            nums.clear();
        }
        if out.iter().any(|&c| !js_space(c as u32)) {
            pages.push(tidy(&String::from_utf16_lossy(&out)));
        }
    }
    Ok(pages)
}

/// One piece of text on a page as it is drawn: where its baseline starts, how wide it is, its letters' size, and
/// whether its font holds only the parts big brackets, roots and sums are built from.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub size: f64,
    pub text: String,
    pub parts: bool,
}

/// One page: its text in drawing order, and its level lines (x from, x to, y) such as fraction bars.
#[derive(Debug, Clone, Default)]
pub struct Drawn {
    pub runs: Vec<Run>,
    pub rules: Vec<(f64, f64, f64)>,
    /// Pictures: how many runs were drawn before it, then x, y (bottom left), width and height.
    pub pictures: Vec<(usize, f64, f64, f64, f64)>,
}

/// Stands for a letter whose shape is on the page but whose name is not known.
pub const LOST: char = '\u{fffd}';

/// One filled shape while it is being drawn. Some makers (MathML and SVG printers) draw equations as shapes with no
/// text behind them. The same letter is always the same path before it is moved into place, so a table of known paths
/// (data/pdf-outlines.tsv) gives the letter back exactly; a letter-sized shape not in it is `LOST`.
struct Outline {
    raw_numbers: Vec<u8>,
    hash: u64,
    first: bool,
    /// The place the shape was drawn from: its own origin is the letter's.
    from: Matrix,
    curves: usize,
    lines: usize,
    boxed: (f64, f64, f64, f64),
}

impl Outline {
    fn new(from: Matrix) -> Self {
        Outline { raw_numbers: Vec::new(), hash: 0xcbf2_9ce4_8422_2325, first: true, from, curves: 0, lines: 0, boxed: (f64::MAX, f64::MIN, f64::MAX, f64::MIN) }
    }
    fn number(&mut self, t: &[u8]) {
        if !self.raw_numbers.is_empty() {
            self.raw_numbers.push(b' ');
        }
        self.raw_numbers.extend_from_slice(t);
    }
    fn step(&mut self, op: &[u8]) {
        let numbers = std::mem::take(&mut self.raw_numbers);
        let bar: &[u8] = if self.first { b"" } else { b"|" };
        for b in bar.iter().chain(&numbers).chain(op) {
            self.hash = (self.hash ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.first = false;
    }
    fn rect(&mut self) {
        self.raw_numbers.clear();
        self.step(b"R");
    }
    fn point(&mut self, op: &[u8], numbers: usize, p: (f64, f64), ctm: &Matrix) {
        if self.first {
            self.from = *ctm;
        }
        self.step(op);
        match op {
            b"c" | b"v" | b"y" => self.curves += 1,
            b"l" => self.lines += 1,
            _ => {}
        }
        if numbers > 0 {
            let b = &mut self.boxed;
            *b = (b.0.min(p.0), b.1.max(p.0), b.2.min(p.1), b.3.max(p.1));
        }
    }
    /// The letter this shape is, `LOST` when it is the size of one but not known, or None for any other drawing.
    fn drawn(&self) -> Option<Run> {
        let (a, z, low, top) = self.boxed;
        if self.curves == 0 && self.lines < 3 {
            return None;
        }
        if let Some((text, wide, em)) = outlines().get(&self.hash) {
            let across = self.from[0].abs();
            return Some(Run { x: self.from[4], y: self.from[5], w: wide * across, size: em * self.from[3].abs(), text: text.clone(), parts: false });
        }
        let (w, h) = (z - a, top - low);
        // Curves, or a letter made of straight strokes in a font's own large units.
        let lettered = self.curves > 0 || self.from[0].abs() < 0.05;
        (lettered && h > 1.2 && h < 30.0 && w > 0.4 && w < 40.0).then(|| Run { x: a, y: low, w, size: (h / 0.7).max(4.0), text: LOST.to_string(), parts: true })
    }
}

/// Known shapes: the hash of the path, its letter, how wide it is and the size of its em, in the path's own units.
fn outlines() -> &'static HashMap<u64, (String, f64, f64)> {
    static T: std::sync::OnceLock<HashMap<u64, (String, f64, f64)>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let row = |l: &str| {
            let mut c = l.split('\t');
            Some((u64::from_str_radix(c.next()?, 16).ok()?, (c.next()?.to_string(), c.next()?.parse().ok()?, c.next()?.parse().ok()?)))
        };
        include_str!("../../data/pdf-outlines.tsv").lines().filter_map(row).collect()
    })
}

type Matrix = [f64; 6];

fn times(a: &Matrix, b: &Matrix) -> Matrix {
    [a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3], a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]]
}

/// The pages of a PDF as drawn: `pdf_pages` with each piece's place kept, for a reader that must tell a power from a
/// digit (pdf_layout.rs). Text set at an angle (a stamp up the margin) is left out.
pub fn pdf_drawn(buf: &[u8]) -> R<Vec<Drawn>> {
    if find(&buf[..buf.len().min(1024)], b"%PDF", 0).is_none() {
        return doc_err("That doesn't look like a PDF inside.");
    }
    let streams = pdf_streams(buf);
    let Fonts { names, metrics, objects, font_map, width_map, symbol_fonts, own_only } = font_maps(buf, &streams);
    let mut merged = CMap::new();
    for (_, c) in names.iter().filter(|(_, c)| !own_only.contains(&Rc::as_ptr(c))) {
        for (k, v) in c.iter() {
            merged.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    let merged = Rc::new(merged);
    let plain = Rc::new(CMap::new());
    let mut widths_of: HashMap<*const CMap, Vec<usize>> = HashMap::new();
    let tok = bre!(r#"\((?:[^()\\]|\\[\s\S]|\((?:[^()\\]|\\[\s\S])*\))*\)|<[0-9a-fA-F\s]*>|\[|\]|-?\d*\.?\d+|\/[^\s/<>\[\]()]+|[A-Za-z*'"]+"#);
    let mut pages = Vec::new();
    let by_num: HashMap<Key, &[u8]> = streams.iter().map(|s| (s.num, &s.text[..])).collect();
    let order = page_order(&objects, &streams);
    // A picture drawn on many pages is a logo or a background, not something the text says.
    let mut uses: HashMap<Key, usize> = HashMap::new();
    for (st, _, drawings) in &order {
        let on: HashSet<Key> = bre!(r"\/([^\s\/<>\[\]()]+)\s+Do\b").captures_iter(st).filter_map(|m| drawings.get(&m[1]).copied()).collect();
        for k in on {
            *uses.entry(k).or_default() += 1;
        }
    }
    let common = (order.len() / 4).max(3);
    let mut left = 64 * 1024 * 1024usize;
    for page in order {
        let (st, here, drawings) = written_out(page, &objects, &by_num, 0, &mut left);
        let mut page = Drawn::default();
        let one: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let (mut ctm, mut saved) = (one, Vec::<Matrix>::new());
        let (mut tm, mut line) = (one, one);
        let (mut size, mut cs, mut ws, mut lead, mut rise, mut stretch) = (1f64, 0f64, 0f64, 0f64, 0f64, 1f64);
        let mut font = merged.clone();
        let mut met: Option<Rc<Metric>> = None;
        let (mut symbol, mut parts) = (false, false);
        let mut last_name: Vec<u8> = Vec::new();
        let mut nums: Vec<f64> = Vec::new();
        // What the next Tj or TJ shows: strings, and moves between them (thousandths of an em).
        let mut show: Vec<Result<(Vec<u16>, f64), f64>> = Vec::new();
        let mut in_array = false;
        let mut path: Vec<(f64, f64, f64)> = Vec::new();
        let mut at = (0f64, 0f64);
        let mut outline = Outline::new(one);
        for m in tok.find_iter(&st) {
            let t = m.as_bytes();
            if t[0] == b'(' || t[0] == b'<' {
                let b = if t[0] == b'(' { pdf_string(t, 0).0 } else { hex_bytes(&t[1..t.len() - 1]) };
                let s = clean_show(&decode_marked(&b, met.as_ref().is_some_and(|m| m.two), met.as_ref().is_none_or(|m| m.plain), &font, &mut widths_of), symbol);
                let two = met.as_ref().is_some_and(|m| m.two);
                let w = match &met {
                    Some(m) => b.chunks(if m.two { 2 } else { 1 }).map(|c| {
                        let code = c.iter().fold(0u32, |a, b| (a << 8) | *b as u32);
                        m.w.get(&key(code as f64)).copied().unwrap_or(m.dw) / 1000.0 * size + cs + if !two && code == 32 { ws } else { 0.0 }
                    }).sum(),
                    None => code_points(&s) as f64 * (0.5 * size + cs),
                };
                if !in_array {
                    show.clear();
                }
                show.push(Ok((s, w)));
                nums.clear();
                continue;
            }
            match t {
                b"[" => {
                    in_array = true;
                    show.clear();
                    continue;
                }
                b"]" => {
                    in_array = false;
                    continue;
                }
                _ => {}
            }
            if t[0] == b'/' {
                last_name = t[1..].to_vec();
                continue;
            }
            if t[0] == b'-' || t[0] == b'.' || t[0].is_ascii_digit() {
                let n = bnumber(t);
                if in_array {
                    show.push(Err(n));
                } else {
                    nums.push(n);
                    outline.number(t);
                }
                continue;
            }
            let n = |back: usize| nums.len().checked_sub(back).map(|i| nums[i]).filter(|x| x.is_finite()).unwrap_or(0.0);
            let six = || -> Matrix { [n(6), n(5), n(4), n(3), n(2), n(1)] };
            match t {
                b"q" => saved.push(ctm),
                b"Q" => ctm = saved.pop().unwrap_or(ctm),
                b"cm" => ctm = times(&six(), &ctm),
                b"Do" => {
                    // A picture fills the unit square. A small one in a line of text is often an equation; what it
                    // shows is lost here, and says so.
                    if drawings.get(&last_name).is_some_and(|k| uses.get(k).copied().unwrap_or(0) < common && objects.get(k).is_some_and(|b| bre!(r"\/Subtype\s*\/Image\b").is_match(b))) {
                        let (w, h) = (ctm[0].abs() + ctm[2].abs(), ctm[1].abs() + ctm[3].abs());
                        let (x, y) = (ctm[4] + ctm[0].min(0.0) + ctm[2].min(0.0), ctm[5] + ctm[1].min(0.0) + ctm[3].min(0.0));
                        if w > 3.0 && h > 3.0 {
                            page.pictures.push((page.runs.len(), x, y, w, h));
                        }
                    }
                }
                b"BT" => {
                    tm = one;
                    line = one;
                }
                b"Tf" => {
                    let own = here.as_ref().and_then(|h| h.get(&last_name));
                    symbol = own.is_some_and(|n| symbol_fonts.contains(n));
                    font = match own {
                        Some(n) => font_map.get(n).cloned().unwrap_or_else(|| plain.clone()),
                        None => names.get(&last_name).cloned().unwrap_or_else(|| merged.clone()),
                    };
                    met = match own {
                        Some(n) => width_map.get(n).cloned(),
                        None => metrics.get(&last_name).cloned(),
                    };
                    parts = own.is_some_and(|k| {
                        let b = objects.get(k).map(|b| base_font(b, &objects)).unwrap_or_default().to_ascii_uppercase();
                        ["CMEX", "MTEX", "EUEX", "TXEX", "PXEX", "LMMATHEXTENSION", "MATHEXT", "TXEXS", "-EXTENSION-", "MT2EX", "SIZE1", "SIZE2", "SIZE3", "SIZE4"].iter().any(|p| b.contains(p))
                    });
                    size = n(1);
                    if size == 0.0 {
                        size = 1.0;
                    }
                }
                b"Tc" => cs = n(1),
                b"Tw" => ws = n(1),
                b"TL" => lead = n(1),
                b"Ts" => rise = n(1),
                b"Tz" => stretch = if n(1) == 0.0 { 1.0 } else { n(1) / 100.0 },
                b"Td" | b"TD" => {
                    if t == b"TD" {
                        lead = -n(1);
                    }
                    line = times(&[1.0, 0.0, 0.0, 1.0, n(2), n(1)], &line);
                    tm = line;
                }
                b"Tm" => {
                    line = six();
                    tm = line;
                }
                b"T*" => {
                    line = times(&[1.0, 0.0, 0.0, 1.0, 0.0, -lead], &line);
                    tm = line;
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if t == b"'" || t == b"\"" {
                        line = times(&[1.0, 0.0, 0.0, 1.0, 0.0, -lead], &line);
                        tm = line;
                    }
                    let mut text: Vec<u16> = Vec::new();
                    let (mut from, mut moved) = (0f64, 0f64);
                    let all = times(&tm, &ctm);
                    let level = all[1].abs() <= 0.05 * all[0].abs() && all[0] > 0.0;
                    let mut put = |text: &mut Vec<u16>, from: f64, to: f64| {
                        if level && text.iter().any(|c| !js_space(*c as u32)) {
                            let p = times(&[1.0, 0.0, 0.0, 1.0, from, rise], &all);
                            page.runs.push(Run { x: p[4], y: p[5], w: (to - from) * all[0], size: (size * all[3]).abs(), text: String::from_utf16_lossy(text), parts });
                        }
                        text.clear();
                    };
                    for part in std::mem::take(&mut show) {
                        match part {
                            Ok((s, w)) => {
                                if text.is_empty() {
                                    from = moved;
                                }
                                text.extend(s);
                                moved += w * stretch;
                            }
                            Err(k) => {
                                let step = -k / 1000.0 * size * stretch;
                                if step.abs() > 0.8 * size.abs() {
                                    // A table's next column, or a jump back: a piece of its own.
                                    put(&mut text, from, moved);
                                } else if k < -180.0 && !text.is_empty() {
                                    text.push(32);
                                }
                                moved += step;
                            }
                        }
                    }
                    put(&mut text, from, moved);
                    tm = times(&[1.0, 0.0, 0.0, 1.0, moved, 0.0], &tm);
                }
                b"BI" => {
                    // A picture in the page itself. Distilled files draw their lines this way, one dot stretched.
                    let (w, h) = (ctm[0].abs() + ctm[2].abs(), ctm[1].abs() + ctm[3].abs());
                    let (x, y) = (ctm[4] + ctm[0].min(0.0) + ctm[2].min(0.0), ctm[5] + ctm[1].min(0.0) + ctm[3].min(0.0));
                    if h < 2.0 && w > 2.0 {
                        page.rules.push((x, x + w, y + h / 2.0));
                    } else if w > 3.0 && h > 3.0 {
                        page.pictures.push((page.runs.len(), x, y, w, h));
                    }
                }
                b"re" => {
                    outline.rect();
                    let p = |x: f64, y: f64| (x * ctm[0] + y * ctm[2] + ctm[4], x * ctm[1] + y * ctm[3] + ctm[5]);
                    let (a, b) = (p(n(4), n(3)), p(n(4) + n(2), n(3) + n(1)));
                    if (a.1 - b.1).abs() < 2.0 {
                        path.push((a.0.min(b.0), a.0.max(b.0), (a.1 + b.1) / 2.0));
                    }
                }
                b"m" | b"l" => {
                    let p = (n(2) * ctm[0] + n(1) * ctm[2] + ctm[4], n(2) * ctm[1] + n(1) * ctm[3] + ctm[5]);
                    if t == b"l" && (p.1 - at.1).abs() < 0.3 {
                        path.push((p.0.min(at.0), p.0.max(at.0), p.1));
                    }
                    at = p;
                    outline.point(t, nums.len(), p, &ctm);
                }
                b"c" | b"v" | b"y" => {
                    let p = (n(2) * ctm[0] + n(1) * ctm[2] + ctm[4], n(2) * ctm[1] + n(1) * ctm[3] + ctm[5]);
                    at = p;
                    outline.point(t, nums.len(), p, &ctm);
                }
                b"h" => outline.point(t, 0, at, &ctm),
                b"f" | b"F" | b"f*" => {
                    match outline.drawn() {
                        Some(r) => {
                            // A publisher's icon (a tick, a boxed arrow) is in the table as a space: it says nothing.
                            page.runs.extend(Some(r).filter(|r| r.text != " "));
                            path.clear();
                        }
                        None => page.rules.extend(path.drain(..).filter(|r| r.1 - r.0 > 2.0)),
                    }
                    outline = Outline::new(ctm);
                }
                b"S" | b"s" | b"B" | b"b" | b"B*" | b"b*" => {
                    outline = Outline::new(ctm);
                    page.rules.extend(path.drain(..).filter(|r| r.1 - r.0 > 2.0));
                }
                b"n" => {
                    path.clear();
                    outline = Outline::new(ctm);
                }
                _ => {}
            }
            nums.clear();
            if !matches!(t, b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re") {
                outline.raw_numbers.clear();
            }
        }
        pages.push(page);
    }
    Ok(pages)
}

// ---------------------------------------------------------------- the one way in

/// docTextFrom: the words in one document, from its bytes.
pub fn doc_text_from(buf: &[u8], ext: &str) -> R<String> {
    let ext = ext.to_lowercase();
    let ext = ext.strip_prefix('.').unwrap_or(&ext);
    if OLD_EXT.contains(&ext) {
        return doc_err(format!("An old .{ext} file is a closed format I can't read on my own. {OFFICE_HINT}"));
    }
    if !DOC_EXT.contains(&ext) {
        return doc_err(format!("A .{ext} file isn't a document I read this way."));
    }
    let text = match ext {
        "pdf" => pdf_text(buf)?,
        "rtf" => rtf_text(buf)?,
        _ => {
            let z = zip_entries(buf, |n| re!(r"(?i-u:\.(?:xml|x?html?|opf|rels))$").is_match(n) || n == "mimetype")?;
            match ext {
                "docx" | "docm" | "dotx" => docx(&z)?,
                "xlsx" | "xlsm" => xlsx(&z)?,
                "pptx" | "ppsx" => pptx(&z)?,
                "epub" => epub(&z)?,
                _ => odf(&z)?,
            }
        }
    };
    Ok(slice16(&text, MAX_OUT))
}

/// `s.slice(0, n)` in UTF-16 units; a pair cut in half loses its first half too.
fn slice16(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        out.push(c);
    }
    out
}

/// docText: the words in a document on the drive.
pub fn doc_text(file: &std::path::Path) -> R<String> {
    let size = std::fs::metadata(file).map_err(|e| DocErr { message: e.to_string(), plain: false })?.len();
    if size > MAX_DOC_BYTES {
        return doc_err(format!("That file is {} MB. I read documents up to {} MB.", (size as f64 / 1048576.0).round(), MAX_DOC_BYTES / 1048576));
    }
    let buf = std::fs::read(file).map_err(|e| DocErr { message: e.to_string(), plain: false })?;
    doc_text_from(&buf, &ext_of(&file.to_string_lossy()))
}

/// Base64 to bytes, for the tests' made-up documents.
#[cfg(test)]
pub fn from_base64(s: &str) -> Vec<u8> {
    tests::b64(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    pub fn b64(s: &str) -> Vec<u8> {
        let val = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        let s: Vec<u8> = s.bytes().filter(|&c| c != b'=' && !c.is_ascii_whitespace()).collect();
        let mut out = Vec::new();
        for ch in s.chunks(4) {
            let n = ch.iter().enumerate().fold(0u32, |n, (i, &c)| n | (val(c) as u32) << (18 - 6 * i));
            out.extend(&n.to_be_bytes()[1..ch.len()]);
        }
        out
    }

    /// Bob's own answers (tests/golden/doctext.json, from tests/prompts/gen-doctext.mjs): every made-up document reads
    /// the same words, or fails with the same words, as his docTextFrom and pdfPages.
    #[test]
    fn a_fonts_own_code_list_and_adobes_glyph_order_are_read() {
        let (two, glyphs) = code_list(b"1 begincodespacerange <00> <ff> endcodespacerange 1 begincidrange <20> <22> 5 endcidrange 1 begincidchar <41> 90 endcidchar").expect("a list");
        assert!(!two);
        assert_eq!((glyphs[&0x20], glyphs[&0x22], glyphs[&0x41]), (5, 7, 90));
        assert!(code_list(b"no list here").is_none());
        let order = adobe_order("ABCDEF+MinionPro-Regular").expect("one of Adobe's");
        assert_eq!((order["0001"].clone(), order["0022"].clone()), (vec![32], vec![65]));
        assert!(!order.contains_key("0060"));
        assert!(adobe_order("ABCDEF+Helvetica").is_none());
    }

    #[test]
    fn a_letter_the_font_does_not_name_is_marked_as_lost() {
        let map: CMap = [("0041".to_string(), vec![65u16])].into_iter().collect();
        assert_eq!(decode_marked(&[0, 0x41, 0, 0x42], true, false, &map, &mut HashMap::new()), vec![65, LOST as u16]);
        // A TeX font's map that holds only its Greek: "2" is its own code, and must not vanish.
        let map: CMap = [("1a".to_string(), vec![0x3c1u16])].into_iter().collect();
        assert_eq!(decode_marked(&[0x32, 0x1a, 0x05], false, true, &map, &mut HashMap::new()), vec![0x32, 0x3c1, LOST as u16]);
        assert_eq!(decode_marked(&[0, 0x32, 0, 0x33], false, true, &map, &mut HashMap::new()), vec![LOST as u16; 2]);
        // TeX's minus sign is code 0: "minus infinity" is two letters, not one two-byte code.
        let signs: CMap = [("00".to_string(), vec![0x2212u16]), ("31".to_string(), vec![0x221e])].into_iter().collect();
        assert_eq!(decode_marked(&[0, 0x31], false, true, &signs, &mut HashMap::new()), vec![0x2212, 0x221e]);
        // A cut-down font with codes of its own: "2" can stand for anything.
        assert_eq!(decode_marked(&[0x32, 0x1a], false, false, &map, &mut HashMap::new()), vec![LOST as u16, 0x3c1]);
    }

    #[test]
    fn documents_read_as_node_reads_them() {
        let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
        let g: Value = serde_json::from_str(&std::fs::read_to_string(golden.join("doctext.json")).unwrap()).unwrap();
        let cases = g["cases"].as_array().unwrap();
        assert!(cases.len() > 60);
        for c in cases {
            let name = c["name"].as_str().unwrap();
            let buf = match c["file"].as_str() {
                Some(f) => std::fs::read(golden.join("docs").join(f)).unwrap(),
                None => b64(c["data"].as_str().unwrap()),
            };
            let ext = c["ext"].as_str().unwrap();
            match doc_text_from(&buf, ext) {
                Ok(t) => assert_eq!(Some(t.as_str()), c["text"].as_str(), "{name}"),
                Err(e) => {
                    assert_eq!(Some(e.message.as_str()), c["error"].as_str(), "{name}");
                    assert_eq!(Some(e.plain), c["docError"].as_bool(), "{name}");
                }
            }
            if let Some(pages) = c.get("pages") {
                let want: Vec<&str> = pages.as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
                assert_eq!(pdf_pages(&buf).unwrap(), want, "{name} pages");
            }
            if let Some(e) = c.get("pagesError") {
                assert_eq!(Some(pdf_pages(&buf).unwrap_err().message.as_str()), e.as_str(), "{name} pages");
            }
        }
        for h in g["html"].as_array().unwrap() {
            assert_eq!(html_text(h["html"].as_str().unwrap()), h["text"].as_str().unwrap());
        }
        for e in g["entities"].as_array().unwrap() {
            assert_eq!(decode_entities(e["text"].as_str().unwrap()), e["out"].as_str().unwrap());
        }
    }

    #[test]
    fn paths_and_sizes_as_node_reads_them() {
        assert_eq!(ext_of("a/b/Report.PDF"), "pdf");
        assert_eq!(ext_of("C:\\docs\\x.docx"), "docx");
        assert_eq!(ext_of(".pdf"), "");
        assert!(is_doc("notes.odt") && !is_doc("notes.txt"));
        assert_eq!(posix_normalize("OEBPS/../a//b/./c/"), "a/b/c/");
        assert_eq!(posix_normalize("../x"), "../x");
        assert_eq!(posix_normalize(""), ".");
        assert_eq!(posix_dirname("OEBPS/content.opf"), "OEBPS");
        assert_eq!(posix_dirname("content.opf"), ".");
        assert_eq!(posix_dirname("/a"), "/");
        let dir = std::env::temp_dir().join(format!("ls-doctext-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.pdf");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_DOC_BYTES + 3 * 1048576).unwrap();
        drop(f);
        let r = doc_text(&big);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(r.unwrap_err().message, "That file is 53 MB. I read documents up to 50 MB.");
    }
}
