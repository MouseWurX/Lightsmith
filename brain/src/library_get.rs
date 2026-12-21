// Filling the knowledge library (library.rs): the readers that turn reference material into pieces, the list of
// sources the app can get for you (data/knowledge-sources.json), and the jobs that download and build a pack on this
// computer. Everything is downloaded and read here; nothing about you or your files is sent anywhere.
//
// Readers (each hands pieces of about a paragraph or two, with the heading they sit under):
//
// - plain text, Markdown and reStructuredText (manuals, tldr pages, project docs, .txt books);
// - HTML and XHTML, and OpenStax's CNXML (tags dropped, headings kept);
// - EPUB books (their XHTML pages, read straight from the zip) and PDF books (pdf-extract);
// - Kiwix ZIM files (Wikipedia's topic sets): every HTML article, references and link lists left out;
// - CODATA's constants table (NIST, one piece per constant) and PubChem's periodic table (one piece per element);
// - benchmark sets (CSV, JSON lines or JSON): one piece per question with its answer, for the benchmark pack the owner
//   chose to have (Dec 7, 2026). Runs made with that pack on are knowledge system tests, never the model's own score.
//
// Sources the app gets for you are fixed in data/knowledge-sources.json (addresses can't come from a settings file).
// Your own folder (books, notes) is read where it is and never copied or sent.

use crate::knowledge::Fact;
use crate::library::{self, Pack};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Longest piece (characters); longer paragraphs are cut at a sentence end where one is near.
pub const PIECE: usize = 1100;
/// Largest single file a folder pack reads (a bigger PDF or text is skipped and named).
const MAX_BOOK: u64 = 512 * 1024 * 1024;

/// The sources the app can get, as shipped.
pub fn sources() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(include_str!("../data/knowledge-sources.json")).expect("knowledge-sources.json is valid"))
}

// ---------------------------------------------------------------- pieces

/// Text cut into pieces under headings: (heading, text), each text at most PIECE characters, empty ones dropped.
/// A line that starts with '#' (Markdown) or is underlined with = - ~ ^ * (reStructuredText, GNU manuals) starts a new
/// heading; paragraphs are joined until the next would make the piece too long.
pub fn pieces(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut heading = String::new();
    let mut cur = String::new();
    let mut para = String::new();
    let flush_para = |para: &mut String, cur: &mut String, out: &mut Vec<(String, String)>, heading: &str| {
        let p = para.split_whitespace().collect::<Vec<_>>().join(" ");
        para.clear();
        if p.is_empty() {
            return;
        }
        if cur.chars().count() + p.chars().count() + 1 > PIECE && !cur.is_empty() {
            out.push((heading.to_string(), std::mem::take(cur)));
        }
        let mut rest = p;
        while rest.chars().count() > PIECE {
            let cut = cut_at(&rest, PIECE);
            let (a, b) = rest.split_at(cut);
            out.push((heading.to_string(), a.trim().to_string()));
            rest = b.trim().to_string();
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(&rest);
    };
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim_end();
        let next = lines.get(i + 1).map(|x| x.trim()).unwrap_or("");
        let underline = !l.trim().is_empty() && next.len() >= 3 && next.len() + 2 >= l.trim().len() && next.chars().all(|c| "=-~^*".contains(c)) && next.chars().collect::<std::collections::HashSet<_>>().len() == 1;
        let md = l.trim_start().starts_with('#') && l.trim_start().trim_start_matches('#').starts_with(' ');
        if underline || md {
            flush_para(&mut para, &mut cur, &mut out, &heading);
            if !cur.is_empty() {
                out.push((heading.clone(), std::mem::take(&mut cur)));
            }
            heading = l.trim().trim_start_matches('#').trim().to_string();
            i += if underline { 2 } else { 1 };
            continue;
        }
        if l.trim().is_empty() {
            flush_para(&mut para, &mut cur, &mut out, &heading);
        } else if !(l.trim().len() >= 3 && l.trim().chars().all(|c| "=-~^*".contains(c))) {
            para.push_str(l.trim());
            para.push(' ');
        }
        i += 1;
    }
    flush_para(&mut para, &mut cur, &mut out, &heading);
    if !cur.is_empty() {
        out.push((heading, cur));
    }
    out.into_iter().filter(|(_, t)| t.chars().any(char::is_alphanumeric)).collect()
}

/// A byte index at most `n` characters in, at the last sentence end in the second half if there is one, else a space.
fn cut_at(s: &str, n: usize) -> usize {
    let end = s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len());
    let head = &s[..end];
    let half = s.char_indices().nth(n / 2).map(|(i, _)| i).unwrap_or(0);
    if let Some(p) = head.rfind(". ").filter(|&p| p > half) {
        return p + 1;
    }
    head.rfind(' ').filter(|&p| p > 0).unwrap_or(end)
}

/// HTML, XHTML or CNXML as plain text: scripts, styles, math annotations and tables of references dropped; headings
/// (h1 to h4, CNXML's title) on lines of their own marked with '#', other block ends as blank lines; entities decoded.
pub fn html_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let lower = html.to_ascii_lowercase();
    let b = html.as_bytes();
    let mut i = 0;
    let mut skip_until: Option<&'static str> = None;
    while i < b.len() {
        if let Some(end) = skip_until {
            match lower[i..].find(end) {
                Some(p) => {
                    i += p + end.len();
                    skip_until = None;
                    continue;
                }
                None => break,
            }
        }
        if b[i] == b'<' {
            let Some(close) = html[i..].find('>') else { break };
            let tag = &lower[i + 1..i + close];
            let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric() || *c == ':').collect();
            let closing = tag.starts_with('/');
            i += close + 1;
            match name.as_str() {
                "script" | "style" | "annotation" | "m:annotation" | "noscript" if !closing => {
                    skip_until = Some(match name.as_str() { "script" => "</script>", "style" => "</style>", "noscript" => "</noscript>", "m:annotation" => "</m:annotation>", _ => "</annotation>" });
                }
                "h1" | "h2" | "h3" | "h4" | "title" => out.push_str(if closing { "\n\n" } else { "\n\n# " }),
                "p" | "div" | "section" | "li" | "br" | "tr" | "para" | "note" | "example" | "exercise" | "list" | "item" | "table" | "figure" | "blockquote" | "pre" | "dd" | "dt" => out.push_str("\n\n"),
                "td" | "th" => out.push(' '),
                _ => {}
            }
            continue;
        }
        let next = html[i..].find('<').map(|p| i + p).unwrap_or(b.len());
        out.push_str(&entities(&html[i..next]));
        i = next;
    }
    // "# " followed straight by a blank line (an empty heading) is dropped.
    out.replace("# \n", "\n")
}

/// The common named entities and every numeric one.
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
        let Some(semi) = rest.as_bytes().iter().take(12).position(|&c| c == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..semi];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "minus" => Some('-'),
            "times" => Some('x'),
            "deg" => Some('°'),
            _ if name.starts_with("#x") || name.starts_with("#X") => u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32),
            _ if name.starts_with('#') => name[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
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

/// Builds the pieces of one document into facts: "<title>" or "<title>: <heading>", ids "<base>-<n>".
pub fn facts_of(base: &str, title: &str, topic: &str, source: &str, licence: &str, text: &str, add: &mut dyn FnMut(Fact)) -> usize {
    let mut n = 0;
    for (h, t) in pieces(text) {
        let ti = if h.is_empty() || title.ends_with(h.as_str()) { title.to_string() } else { format!("{title}: {h}") };
        add(Fact { plugin: String::new(), id: format!("{base}-{n}"), topic: topic.into(), title: ti, text: t, patch: String::new(), source: source.into(), date: String::new(), licence: licence.into() });
        n += 1;
    }
    n
}

/// Wikipedia articles end in lists of links and sources; those parts are left out.
fn article_body(text: &str) -> &str {
    let mut end = text.len();
    for h in ["\n# References", "\n# See also", "\n# External links", "\n# Notes", "\n# Further reading", "\n# Bibliography", "\n# Sources"] {
        if let Some(p) = text.find(h) {
            end = end.min(p);
        }
    }
    &text[..end]
}

// ---------------------------------------------------------------- ZIM (Kiwix)

fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap_or([0; 4]))
}
fn u64le(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or([0; 8]))
}

fn read_at(f: &mut std::fs::File, at: u64, n: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; n];
    f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let got = f.read(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(got);
    Ok(buf)
}

/// Every HTML article of a ZIM file, handed to `each` as (title, path, html), one cluster read at a time.
pub fn zim_articles(file: &Path, each: &mut dyn FnMut(&str, &str, &str)) -> Result<usize, String> {
    let mut f = std::fs::File::open(file).map_err(|e| format!("can't open {}: {e}", file.display()))?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let h = read_at(&mut f, 0, 80)?;
    if h.len() < 80 || u32le(&h, 0) != 72_173_914 {
        return Err(format!("{} is not a ZIM file", file.display()));
    }
    let entries = u32le(&h, 24) as usize;
    let clusters = u32le(&h, 28) as usize;
    let (path_ptr, cluster_ptr, mime_pos, checksum) = (u64le(&h, 32), u64le(&h, 48), u64le(&h, 56), u64le(&h, 72));
    // Mime types: zero-ended strings, the list ends with an empty one.
    let mime_raw = read_at(&mut f, mime_pos, 4096)?;
    let mimes: Vec<String> = mime_raw.split(|&c| c == 0).take_while(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    let html: Vec<u16> = mimes.iter().enumerate().filter(|(_, m)| m.starts_with("text/html")).map(|(i, _)| i as u16).collect();
    let ptrs = read_at(&mut f, path_ptr, entries * 8)?;
    let cptrs = read_at(&mut f, cluster_ptr, clusters * 8)?;
    if ptrs.len() < entries * 8 || cptrs.len() < clusters * 8 {
        return Err(format!("{} is cut short", file.display()));
    }
    // (cluster, blob, title, path) for each HTML article in the content namespace.
    let mut arts: Vec<(u32, u32, String, String)> = Vec::new();
    for i in 0..entries {
        let at = u64le(&ptrs, i * 8);
        let e = read_at(&mut f, at, 16 + 512)?;
        if e.len() < 16 {
            continue;
        }
        let mime = u16le(&e, 0);
        let ns = e[3];
        if mime >= 0xfffd || !html.contains(&mime) || !(ns == b'C' || ns == b'A') {
            continue;
        }
        let (cluster, blob) = (u32le(&e, 8), u32le(&e, 12));
        let rest = &e[16..];
        let mut parts = rest.splitn(3, |&c| c == 0);
        let path = String::from_utf8_lossy(parts.next().unwrap_or(&[])).into_owned();
        let title = String::from_utf8_lossy(parts.next().unwrap_or(&[])).into_owned();
        let title = if title.is_empty() { path.replace('_', " ") } else { title };
        arts.push((cluster, blob, title, path));
    }
    arts.sort_by_key(|a| (a.0, a.1));
    let mut done = 0;
    let mut i = 0;
    while i < arts.len() {
        let c = arts[i].0 as usize;
        let start = if c < clusters { u64le(&cptrs, c * 8) } else { 0 };
        let end = if c + 1 < clusters { u64le(&cptrs, (c + 1) * 8) } else if checksum > start { checksum } else { len };
        let blobs = if c < clusters && end > start { cluster_blobs(&read_at(&mut f, start, (end - start) as usize)?).unwrap_or_default() } else { Vec::new() };
        while i < arts.len() && arts[i].0 as usize == c {
            let (_, b, title, path) = &arts[i];
            if let Some(body) = blobs.get(*b as usize) {
                each(title, path, &String::from_utf8_lossy(body));
                done += 1;
            }
            i += 1;
        }
    }
    Ok(done)
}

/// A cluster's blobs: its first byte says how it is packed (1 none, 4 xz, 5 zstd; 0x10 marks 8-byte offsets).
fn cluster_blobs(raw: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let Some((&info, body)) = raw.split_first() else { return Ok(Vec::new()) };
    let data: Vec<u8> = match info & 0x0f {
        0 | 1 => body.to_vec(),
        4 => {
            let mut out = Vec::new();
            lzma_rs::xz_decompress(&mut std::io::BufReader::new(body), &mut out).map_err(|e| format!("xz: {e:?}"))?;
            out
        }
        5 => {
            let mut out = Vec::new();
            let mut d = ruzstd::decoding::StreamingDecoder::new(body).map_err(|e| format!("zstd: {e}"))?;
            d.read_to_end(&mut out).map_err(|e| format!("zstd: {e}"))?;
            out
        }
        k => return Err(format!("cluster packing {k} is not known")),
    };
    let wide = info & 0x10 != 0;
    let w = if wide { 8 } else { 4 };
    if data.len() < w {
        return Ok(Vec::new());
    }
    let off = |i: usize| -> usize { if wide { u64le(&data, i * w) as usize } else { u32le(&data, i * w) as usize } };
    let n = off(0) / w;
    let mut out = Vec::with_capacity(n.saturating_sub(1));
    for i in 0..n.saturating_sub(1) {
        if (i + 2) * w > data.len() {
            break;
        }
        let (a, b) = (off(i), off(i + 1));
        if a <= b && b <= data.len() {
            out.push(data[a..b].to_vec());
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- tables

/// NIST's CODATA table (allascii.txt): one piece per constant, with its value, uncertainty and unit.
pub fn codata(text: &str, source: &str, add: &mut dyn FnMut(Fact)) -> usize {
    let mut n = 0;
    let mut started = false;
    for l in text.lines() {
        if l.starts_with("----") {
            started = true;
            continue;
        }
        if !started || l.trim().is_empty() || l.len() < 60 {
            continue;
        }
        // Columns: quantity (to the first run of 2+ spaces), value, uncertainty, unit.
        let Some((name, rest)) = l.get(..60).zip(l.get(60..)) else { continue };
        let name = name.trim();
        let rest: Vec<&str> = rest.split("  ").map(str::trim).filter(|s| !s.is_empty()).collect();
        if name.is_empty() || rest.is_empty() {
            continue;
        }
        let value = rest[0].replace(' ', "");
        let unc = rest.get(1).map(|s| s.replace(' ', "")).unwrap_or_default();
        let unit = rest.get(2).copied().unwrap_or("");
        let exact = unc.contains("exact");
        let text = format!("The {name} is {value}{}{}.", if unit.is_empty() { String::new() } else { format!(" {unit}") }, if exact { " (exact)".to_string() } else if unc.is_empty() { String::new() } else { format!(", standard uncertainty {unc}") });
        let id: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
        add(Fact { plugin: String::new(), id: format!("codata-{id}"), topic: "physical constants".into(), title: format!("{name} (CODATA)"), text, patch: String::new(), source: source.into(), date: String::new(), licence: "Public domain (NIST)".into() });
        n += 1;
    }
    n
}

/// One CSV line split into fields (quotes and doubled quotes as RFC 4180).
pub fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// CSV records, with quoted fields that run over several lines kept whole.
pub fn csv_records(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut rec = String::new();
    for l in text.lines() {
        if !rec.is_empty() {
            rec.push('\n');
        }
        rec.push_str(l);
        if rec.chars().filter(|&c| c == '"').count() % 2 == 0 {
            out.push(csv_fields(&rec));
            rec.clear();
        }
    }
    if !rec.is_empty() {
        out.push(csv_fields(&rec));
    }
    out
}

/// PubChem's periodic table CSV: one piece per element with every column it has.
pub fn elements(text: &str, source: &str, add: &mut dyn FnMut(Fact)) -> usize {
    let recs = csv_records(text);
    let Some((head, rows)) = recs.split_first() else { return 0 };
    let col = |r: &Vec<String>, k: &str| head.iter().position(|h| h == k).and_then(|i| r.get(i)).cloned().unwrap_or_default();
    let mut n = 0;
    for r in rows {
        let name = col(r, "Name");
        if name.is_empty() {
            continue;
        }
        let parts: Vec<String> = head.iter().zip(r).filter(|(h, v)| !v.is_empty() && *h != "Name" && *h != "CPKHexColor").map(|(h, v)| format!("{h}: {v}")).collect();
        add(Fact { plugin: String::new(), id: format!("element-{}", col(r, "AtomicNumber")), topic: "chemistry elements".into(), title: format!("{name} ({}), element {}", col(r, "Symbol"), col(r, "AtomicNumber")), text: format!("{}.", parts.join("; ")), patch: String::new(), source: source.into(), date: String::new(), licence: "Public domain (PubChem, NCBI)".into() });
        n += 1;
    }
    n
}

// ---------------------------------------------------------------- benchmark sets

const Q_KEYS: &[&str] = &["question", "Question", "problem", "Problem", "prompt", "input", "query"];
const A_KEYS: &[&str] = &["answer", "Answer", "Correct Answer", "final_answer", "solution", "target", "output", "label"];

/// One question row as a piece: the question, its choices when the set lists wrong ones (GPQA), and its answer.
pub fn question_fact(set: &str, n: usize, row: &serde_json::Map<String, Value>, source: &str, licence: &str) -> Option<Fact> {
    let s = |k: &str| row.get(k).map(|v| match v { Value::String(s) => s.trim().to_string(), Value::Null => String::new(), o => o.to_string() }).unwrap_or_default();
    let q = Q_KEYS.iter().map(|k| s(k)).find(|v| !v.is_empty())?;
    let a = A_KEYS.iter().map(|k| s(k)).find(|v| !v.is_empty())?;
    let wrong: Vec<String> = (1..=5).map(|i| s(&format!("Incorrect Answer {i}"))).filter(|v| !v.is_empty()).collect();
    let mut text = format!("Question: {q}");
    if !wrong.is_empty() {
        text.push_str(&format!("\nWrong choices: {}", wrong.join(" | ")));
    }
    text.push_str(&format!("\nAnswer: {a}"));
    let id = ["id", "ID", "Record ID", "unique_id", "problem_id"].iter().map(|k| s(k)).find(|v| !v.is_empty()).unwrap_or_else(|| n.to_string());
    let topic = ["Subdomain", "subject", "category", "type", "High-level domain"].iter().map(|k| s(k)).find(|v| !v.is_empty()).unwrap_or_default();
    if text.chars().count() > 1200 {
        // Long questions keep their start and the answer, which the lookup must not lose.
        let tail = format!(" ... Answer: {a}");
        text = format!("{}{}", text.chars().take(1200usize.saturating_sub(tail.chars().count())).collect::<String>(), tail);
    }
    Some(Fact { plugin: String::new(), id: format!("{set}-{id}"), topic: format!("benchmark {set}{}", if topic.is_empty() { String::new() } else { format!(", {topic}") }), title: format!("{set} question {id}"), text, patch: String::new(), source: source.into(), date: String::new(), licence: licence.into() })
}

/// The rows of a benchmark file: CSV with a header line, JSON lines, or a JSON array (or {"rows": [{"row": {}}]} as
/// Hugging Face's dataset viewer gives them).
pub fn rows_of(name: &str, text: &str) -> Vec<serde_json::Map<String, Value>> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".csv") {
        let recs = csv_records(text);
        let Some((head, rows)) = recs.split_first() else { return Vec::new() };
        return rows.iter().map(|r| head.iter().cloned().zip(r.iter().map(|v| Value::String(v.clone()))).collect()).collect();
    }
    if let Ok(v) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        if let Some(list) = v.get("rows").and_then(Value::as_array).cloned().or_else(|| v.as_array().cloned()) {
            return list.into_iter().filter_map(|x| x.get("row").cloned().unwrap_or(x).as_object().cloned()).collect();
        }
    }
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter_map(|v| v.as_object().cloned()).collect()
}

// ---------------------------------------------------------------- your folder

/// The files a folder pack reads, sorted, with the ones skipped (too big) named. Hidden folders are left out.
pub fn folder_files(dir: &Path) -> (Vec<PathBuf>, Vec<String>) {
    const KINDS: &[&str] = &["txt", "md", "rst", "html", "htm", "xhtml", "epub", "pdf", "csv", "jsonl", "json"];
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
            if md.is_dir() {
                stack.push(p);
            } else if md.is_file() {
                let ext = p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                if !KINDS.contains(&ext.as_str()) {
                    continue;
                }
                if md.len() > MAX_BOOK {
                    skipped.push(format!("{name} is bigger than 512 MB"));
                    continue;
                }
                out.push(p);
            }
        }
    }
    out.sort();
    (out, skipped)
}

/// The text of one book or document (EPUB pages in their zip order, PDF through pdf-extract, HTML without tags).
/// The text of a PDF's bytes. pdf-extract can panic on a damaged file; one bad book must not stop the pack.
pub fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes)).map_err(|_| "the PDF could not be read".to_string())?.map_err(|e| format!("the PDF could not be read ({e})"))
}

pub fn book_text(file: &Path) -> Result<String, String> {
    let ext = file.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => pdf_text(&std::fs::read(file).map_err(|e| e.to_string())?),
        "epub" => {
            let (list, _) = crate::zip::read_list(file)?;
            let mut pages: Vec<_> = list.into_iter().filter(|e| { let n = e.name.to_ascii_lowercase(); n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm") }).collect();
            pages.sort_by(|a, b| a.at.cmp(&b.at));
            let mut out = String::new();
            for p in pages {
                out.push_str(&html_text(&String::from_utf8_lossy(&crate::zip::read_entry(file, &p)?)));
                out.push_str("\n\n");
            }
            Ok(out)
        }
        "html" | "htm" | "xhtml" => Ok(html_text(&String::from_utf8_lossy(&std::fs::read(file).map_err(|e| e.to_string())?))),
        _ => Ok(String::from_utf8_lossy(&std::fs::read(file).map_err(|e| e.to_string())?).into_owned()),
    }
}

/// Reads every file of a folder into `add`. A benchmark folder's CSV and JSON files become question pieces; a book
/// folder's become text. Returns the files read and what was skipped or failed.
pub fn read_folder(dir: &Path, benchmark: bool, licence: &str, add: &mut dyn FnMut(Fact)) -> (usize, Vec<String>) {
    let (files, mut problems) = folder_files(dir);
    let mut read = 0;
    for (i, f) in files.iter().enumerate() {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ext = f.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let source = f.strip_prefix(dir).map(|p| p.to_string_lossy().into_owned()).unwrap_or(name.clone());
        let table = ["csv", "jsonl", "json"].contains(&ext.as_str());
        if benchmark != table {
            // A book folder leaves data files out; a benchmark folder reads only them.
            continue;
        }
        if benchmark {
            match std::fs::read_to_string(f) {
                Ok(t) => {
                    let rows = rows_of(&name, &t);
                    let before = read;
                    for (n, r) in rows.iter().enumerate() {
                        if let Some(x) = question_fact(&stem, n, r, &source, licence) {
                            add(x);
                        }
                    }
                    if rows.is_empty() {
                        problems.push(format!("{name}: no question rows found"));
                    } else {
                        read = before + 1;
                    }
                }
                Err(e) => problems.push(format!("{name}: {e}")),
            }
            continue;
        }
        match book_text(f) {
            Ok(t) => {
                let title = stem.replace(['_', '-'], " ");
                if facts_of(&format!("f{i}"), &title, "your books", &source, licence, &t, add) > 0 {
                    read += 1;
                } else {
                    problems.push(format!("{name}: no text found (a scanned book has pictures of pages, not text)"));
                }
            }
            Err(e) => problems.push(format!("{name}: {e}")),
        }
    }
    (read, problems)
}

// ---------------------------------------------------------------- getting a source

/// The newest file in a web folder listing named `<prefix>_YYYY-MM.zim`.
pub fn newest_in_listing(listing: &str, prefix: &str) -> Option<String> {
    let mut best: Option<String> = None;
    let mut rest = listing;
    let want = format!("{prefix}_");
    while let Some(p) = rest.find(&want) {
        let tail = &rest[p + want.len()..];
        if tail.len() >= 11 && tail.as_bytes()[..7].iter().enumerate().all(|(i, c)| if i == 4 { *c == b'-' } else { c.is_ascii_digit() }) && tail.get(7..11) == Some(".zim") {
            let name = format!("{prefix}_{}.zim", &tail[..7]);
            if best.as_ref().is_none_or(|b| name > *b) {
                best = Some(name);
            }
        }
        rest = &rest[p + want.len()..];
    }
    best
}

/// Downloads `url` to `to` with curl (connect time limit only, never a whole-transfer limit; https only; no headers
/// of ours). Written beside it first and moved into place when whole.
pub fn download(url: &str, to: &Path) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("only https addresses are downloaded".into());
    }
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = to.with_extension("part");
    let st = std::process::Command::new("curl")
        .args(["-sS", "-L", "--fail", "--proto", "=https", "--connect-timeout", "30", "-C", "-", "-o"])
        .arg(&part)
        .arg("--")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|_| "curl is missing".to_string())?;
    if !st.status.success() {
        return Err(format!("download failed: {}", String::from_utf8_lossy(&st.stderr).trim()));
    }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// The text of a web page (a folder listing), through curl.
fn page(url: &str) -> Result<String, String> {
    let out = std::process::Command::new("curl")
        .args(["-sS", "-L", "--fail", "--proto", "=https", "--connect-timeout", "30", "--"])
        .arg(url)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| "curl is missing".to_string())?;
    if !out.status.success() {
        return Err(format!("{url} did not answer: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What a job is doing now, by pack id (shown by GET /api/knowledge/packs).
pub fn jobs() -> &'static Mutex<HashMap<String, Value>> {
    static J: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
    J.get_or_init(Default::default)
}

pub fn say(id: &str, state: &str, words: &str) {
    jobs().lock().unwrap_or_else(|e| e.into_inner()).insert(id.into(), json!({ "state": state, "says": words }));
}

/// Reads one downloaded item of a source into `add`. `kind` is the item's "read" in knowledge-sources.json.
pub fn read_item(kind: &str, file: &Path, item: &Value, licence: &str, add: &mut dyn FnMut(Fact)) -> Result<usize, String> {
    let source = item.get("credit").or_else(|| item.get("url")).and_then(Value::as_str).unwrap_or("").to_string();
    let topic = item.get("topic").and_then(Value::as_str).unwrap_or("").to_string();
    let base = item.get("id").and_then(Value::as_str).unwrap_or("x").to_string();
    match kind {
        "zim" => {
            let mut n = 0usize;
            let mut k = 0usize;
            zim_articles(file, &mut |title, path, html| {
                let text = html_text(html);
                n += facts_of(&format!("{base}-{k}"), title, &topic, &format!("{source} ({path})"), licence, article_body(&text), add);
                k += 1;
            })?;
            Ok(n)
        }
        "codata" => Ok(codata(&std::fs::read_to_string(file).map_err(|e| e.to_string())?, &source, add)),
        "elements" => Ok(elements(&std::fs::read_to_string(file).map_err(|e| e.to_string())?, &source, add)),
        "pdf" => {
            let title = item.get("title").and_then(Value::as_str).unwrap_or(&base).to_string();
            Ok(facts_of(&base, &title, &topic, &source, licence, &pdf_text(&std::fs::read(file).map_err(|e| e.to_string())?)?, add))
        }
        "text" => {
            let title = item.get("title").and_then(Value::as_str).unwrap_or(&base).to_string();
            Ok(facts_of(&base, &title, &topic, &source, licence, &String::from_utf8_lossy(&std::fs::read(file).map_err(|e| e.to_string())?), add))
        }
        "zip" => {
            // Files inside the zip whose path holds one of "take" and ends in one of "ext".
            let take: Vec<String> = item.get("take").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let ext: Vec<String> = item.get("ext").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let (list, _) = crate::zip::read_list(file)?;
            let mut n = 0;
            for (i, e) in list.iter().enumerate() {
                if e.dir || e.link || !(take.is_empty() || take.iter().any(|t| e.name.contains(t.as_str()))) || !ext.iter().any(|x| e.name.ends_with(x.as_str())) {
                    continue;
                }
                let bytes = crate::zip::read_entry(file, e)?;
                let markup = e.name.ends_with(".cnxml") || e.name.ends_with(".html") || e.name.ends_with(".xhtml");
                let text = if e.name.ends_with(".pdf") {
                    // A course's lecture notes and problem sets; a PDF that can't be read is skipped, not fatal.
                    match pdf_text(&bytes) { Ok(t) => t, Err(_) => continue }
                } else if markup {
                    html_text(&String::from_utf8_lossy(&bytes))
                } else {
                    String::from_utf8_lossy(&bytes).into_owned()
                };
                // A document's own first heading names it; else its path.
                let first = pieces(&text).into_iter().find(|(h, _)| !h.is_empty()).map(|(h, _)| h);
                let fallback = e.name.rsplit('/').nth(if e.name.ends_with("index.cnxml") { 1 } else { 0 }).unwrap_or(&e.name).to_string();
                let title = format!("{}: {}", item.get("title").and_then(Value::as_str).unwrap_or(&base), first.unwrap_or(fallback));
                n += facts_of(&format!("{base}-{i}"), &title, &topic, &format!("{source} ({})", e.name), licence, &text, add);
            }
            Ok(n)
        }
        k => Err(format!("unknown reader {k}")),
    }
}

/// Gets every item of source `id` (downloads into <library>/.downloads/<id>/, reused when already whole) and builds the
/// pack. Runs on its own thread; progress goes to `jobs()`.
pub fn get_source(lib: &Path, id: &str, today: &str) -> Result<library::Built, String> {
    let src = sources()["sources"].as_array().into_iter().flatten().find(|s| s["id"] == json!(id)).cloned().ok_or("no such source")?;
    let licence = src["licence"].as_str().unwrap_or("").to_string();
    let meta = Pack { id: id.into(), name: src["name"].as_str().unwrap_or(id).into(), kind: src["kind"].as_str().unwrap_or("reference").into(), licence: licence.clone(), source: src["credit"].as_str().unwrap_or("").into(), facts: 0, built: String::new() };
    let items: Vec<Value> = src["items"].as_array().cloned().unwrap_or_default();
    let dl = lib.join(".downloads").join(id);
    let mut files = Vec::new();
    let mut missed: Vec<String> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let url = match (it.get("url").and_then(Value::as_str), it.get("listing").and_then(Value::as_str), it.get("prefix").and_then(Value::as_str)) {
            (Some(u), _, _) => u.to_string(),
            (None, Some(l), Some(p)) => {
                say(id, "busy", &format!("Finding the newest {p}"));
                let name = newest_in_listing(&page(l)?, p).ok_or(format!("no {p} file in {l}"))?;
                format!("{}{name}", if l.ends_with('/') { l.to_string() } else { format!("{l}/") })
            }
            _ => return Err(format!("item {} has no address", i + 1)),
        };
        let name = url.rsplit('/').next().unwrap_or("file").split('?').next().unwrap_or("file").to_string();
        let file = dl.join(format!("{i}-{}-{name}", it.get("id").and_then(Value::as_str).unwrap_or("item")));
        if !file.is_file() {
            say(id, "busy", &format!("Downloading {} of {}: {}", i + 1, items.len(), it.get("credit").and_then(Value::as_str).unwrap_or(&name)));
            // One item that fails (a moved manual) is named and skipped; the rest still make the pack.
            if let Err(e) = download(&url, &file) {
                missed.push(format!("{}: {e}", it.get("credit").and_then(Value::as_str).unwrap_or(&name)));
                continue;
            }
        }
        files.push((file, it.clone()));
    }
    if files.is_empty() {
        return Err(missed.join("; "));
    }
    say(id, "busy", "Building the index");
    let mut out = library::build_from(lib, &meta, today, &mut |add: &mut dyn FnMut(Fact)| {
        for (f, it) in &files {
            if let Err(e) = read_item(it["read"].as_str().unwrap_or(""), f, it, &licence, add) {
                missed.push(format!("{}: {e}", it.get("credit").and_then(Value::as_str).unwrap_or("an item")));
            }
        }
        Ok(())
    });
    if let Ok(done) = out.as_mut() {
        done.problems.extend(missed);
        if missed_none(done) {
            let _ = std::fs::remove_dir_all(&dl);
        }
    }
    out
}

/// Downloads are kept for another try only when something was missed.
fn missed_none(done: &library::Built) -> bool {
    done.problems.is_empty()
}

// ---------------------------------------------------------------- routes (group "knowledge")

fn today() -> String {
    crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0))
}

pub fn busy(id: &str) -> bool {
    jobs().lock().unwrap_or_else(|e| e.into_inner()).get(id).is_some_and(|j| j["state"] == "busy")
}

/// GET /api/knowledge/sources: what the app can get, each with its size, licence, what it helps with, and whether it
/// is installed or being got now.
pub fn get_sources(b: &crate::Brain, _c: &crate::Call) -> crate::Reply {
    let lib = library::dir(&b.home);
    let have: Vec<String> = library::packs(&lib).0.into_iter().map(|p| p.id).collect();
    let j = jobs().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let rows: Vec<Value> = sources()["sources"].as_array().into_iter().flatten().map(|s| {
        let id = s["id"].as_str().unwrap_or("");
        json!({ "id": id, "name": s["name"], "kind": s["kind"], "size": s["size"], "helps": s["helps"], "licence": s["licence"], "credit": s["credit"], "about": s["about"], "installed": have.iter().any(|h| h == id), "job": j.get(id).cloned().unwrap_or(Value::Null) })
    }).collect();
    let mine: Vec<Value> = j.iter().filter(|(k, _)| !rows.iter().any(|r| r["id"] == json!(k))).map(|(k, v)| json!({ "id": k, "job": v })).collect();
    crate::Reply::ok(json!({ "sources": rows, "other": mine }))
}

/// POST /api/knowledge/sources/get {id}: downloads and builds a source's pack in the background. Local callers only.
pub fn post_get(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can get knowledge packs.");
    }
    let id = c.body.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str).unwrap_or("").to_string();
    if !sources()["sources"].as_array().into_iter().flatten().any(|s| s["id"] == json!(id)) {
        return crate::Reply::err(400, "no such source");
    }
    if busy(&id) {
        return crate::Reply::ok(json!({ "ok": true, "id": id, "already": true }));
    }
    let lib = library::dir(&b.home);
    say(&id, "busy", "Starting");
    let job = id.clone();
    std::thread::spawn(move || match get_source(&lib, &job, &today()) {
        Ok(done) if done.problems.is_empty() => say(&job, "done", &format!("Ready: {} pieces.", done.facts)),
        Ok(done) => say(&job, "done", &format!("Ready: {} pieces. Missed: {}", done.facts, done.problems.join("; "))),
        Err(e) => say(&job, "failed", &e),
    });
    crate::Reply::ok(json!({ "ok": true, "id": id }))
}

/// POST /api/knowledge/packs/folder {path, id, name, kind: "yours" | "benchmark", licence}: builds a pack from a folder
/// on this computer (books, notes, or benchmark files) in the background. The files are read where they are, never
/// copied or sent. Local callers only.
pub fn post_folder(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can add knowledge packs.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let s = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let dir = PathBuf::from(s("path"));
    if !dir.is_dir() {
        return crate::Reply::err(400, "That folder isn't there.");
    }
    let kind = if s("kind") == "benchmark" { "benchmark" } else { "yours" };
    let id = if s("id").is_empty() { if kind == "benchmark" { "benchmark-sets".to_string() } else { "your-books".to_string() } } else { s("id") };
    if !library::valid_id(&id) {
        return crate::Reply::err(400, "a pack id is 1 to 64 lower-case letters, digits and dashes");
    }
    if busy(&id) {
        return crate::Reply::ok(json!({ "ok": true, "id": id, "already": true }));
    }
    let name = if s("name").is_empty() { if kind == "benchmark" { "Benchmark sets".to_string() } else { "Your books".to_string() } } else { s("name") };
    let licence = if s("licence").is_empty() { if kind == "benchmark" { "Each set's own terms; kept on this computer".to_string() } else { "Your own files; kept on this computer".to_string() } } else { s("licence") };
    let meta = Pack { id: id.clone(), name, kind: kind.into(), licence: licence.clone(), source: dir.to_string_lossy().into_owned(), facts: 0, built: String::new() };
    let lib = library::dir(&b.home);
    say(&id, "busy", "Reading the folder");
    let job = id.clone();
    std::thread::spawn(move || {
        let mut problems = Vec::new();
        let r = library::build_from(&lib, &meta, &today(), &mut |add: &mut dyn FnMut(Fact)| {
            problems = read_folder(&dir, kind == "benchmark", &licence, add).1;
            Ok(())
        });
        match r {
            Ok(done) => say(&job, "done", &format!("Ready: {} pieces.{}", done.facts, if problems.is_empty() { String::new() } else { format!(" Skipped: {}", problems.iter().take(5).cloned().collect::<Vec<_>>().join("; ")) })),
            Err(e) => say(&job, "failed", &if problems.is_empty() { e } else { format!("{e}. {}", problems.iter().take(5).cloned().collect::<Vec<_>>().join("; ")) }),
        }
    });
    crate::Reply::ok(json!({ "ok": true, "id": id }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(f: impl FnOnce(&mut dyn FnMut(Fact))) -> Vec<Fact> {
        let mut v = Vec::new();
        f(&mut |x| v.push(x));
        v
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lightsmith-library-get-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_shipped_source_list_is_whole() {
        let s = sources()["sources"].as_array().unwrap();
        assert!(s.len() >= 8);
        for x in s {
            let id = x["id"].as_str().unwrap();
            assert!(library::valid_id(id), "{id}");
            for k in ["name", "kind", "licence", "credit", "size", "helps"] {
                assert!(x[k].as_str().is_some_and(|v| !v.is_empty()), "{id} needs {k}");
            }
            for it in x["items"].as_array().unwrap() {
                let read = it["read"].as_str().unwrap();
                assert!(["zim", "codata", "elements", "text", "zip", "pdf"].contains(&read), "{id}: {read}");
                let url = it["url"].as_str().or(it["listing"].as_str()).unwrap();
                assert!(url.starts_with("https://"), "{id}: {url}");
            }
        }
    }

    #[test]
    fn text_is_cut_under_its_headings() {
        let t = "Intro line.\n\nHeat\n====\n\nHeat flows from hot to cold.\n\nMore on heat.\n\n## Work\nWork is force times distance.\n";
        let p = pieces(t);
        assert_eq!(p[0], ("".to_string(), "Intro line.".to_string()));
        assert_eq!(p[1], ("Heat".to_string(), "Heat flows from hot to cold. More on heat.".to_string()));
        assert_eq!(p[2], ("Work".to_string(), "Work is force times distance.".to_string()));
        let long = format!("{} End.", "Sentence here. ".repeat(200));
        assert!(pieces(&long).iter().all(|(_, t)| t.chars().count() <= PIECE));
    }

    #[test]
    fn html_and_cnxml_lose_their_tags_but_keep_headings() {
        let h = "<html><head><style>p{}</style></head><body><h2>Ohm&#39;s law</h2><p>V = I&nbsp;R &amp; more.</p><script>x()</script><p>Second.</p></body></html>";
        let t = html_text(h);
        assert_eq!(pieces(&t), vec![("Ohm's law".to_string(), "V = I R & more. Second.".to_string())]);
        let c = "<document><title>Newton's Laws</title><content><section><title>First law</title><para>A body at rest stays at rest.</para></section></content></document>";
        let p = pieces(&html_text(c));
        assert_eq!(p, vec![("First law".to_string(), "A body at rest stays at rest.".to_string())]);
        assert_eq!(entities("&lt;a&gt; &#x41; &bogus; &"), "<a> A &bogus; &");
    }

    #[test]
    fn wikipedia_reference_lists_are_left_out() {
        let t = "# Entropy\n\nEntropy is a measure.\n\n# References\n\n1. A book.";
        assert_eq!(article_body(t), "# Entropy\n\nEntropy is a measure.\n");
    }

    #[test]
    fn codata_constants_become_one_piece_each() {
        let t = format!("  Fundamental Physical Constants\n\n  Quantity{:52}Value                 Uncertainty           Unit\n-----------------------------------------------------------------------------------------------------------------------------\n{:<60}{:<22}{:<22}{}\n{:<60}{:<22}{:<22}{}\n",
            "", "Boltzmann constant", "1.380 649 e-23", "(exact)", "J K^-1", "electron mass", "9.109 383 7139 e-31", "0.000 000 0028 e-31", "kg");
        let v = collect(|add| { codata(&t, "NIST", add); });
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].text, "The Boltzmann constant is 1.380649e-23 J K^-1 (exact).");
        assert_eq!(v[1].text, "The electron mass is 9.1093837139e-31 kg, standard uncertainty 0.0000000028e-31.");
        assert_eq!(v[0].id, "codata-boltzmann-constant");
    }

    #[test]
    fn elements_and_csv_with_quotes() {
        assert_eq!(csv_fields(r#"a,"b, c","d ""e""""#), vec!["a", "b, c", r#"d "e""#]);
        let t = "\"AtomicNumber\",\"Symbol\",\"Name\",\"AtomicMass\",\"CPKHexColor\"\n\"1\",\"H\",\"Hydrogen\",\"1.0080\",\"FFFFFF\"\n";
        let v = collect(|add| { elements(t, "PubChem", add); });
        assert_eq!(v[0].title, "Hydrogen (H), element 1");
        assert_eq!(v[0].text, "AtomicNumber: 1; Symbol: H; AtomicMass: 1.0080.");
    }

    #[test]
    fn benchmark_rows_from_gpqa_csv_jsonl_and_the_dataset_viewer() {
        let gpqa = "Question,Correct Answer,Incorrect Answer 1,Incorrect Answer 2,Incorrect Answer 3,Record ID,Subdomain\n\"What is 2+2,\nreally?\",4,3,5,22,rec1,Arithmetic\n";
        let rows = rows_of("gpqa_diamond.csv", gpqa);
        let f = question_fact("gpqa_diamond", 0, &rows[0], "file", "terms").unwrap();
        assert_eq!(f.text, "Question: What is 2+2,\nreally?\nWrong choices: 3 | 5 | 22\nAnswer: 4");
        assert_eq!((f.id.as_str(), f.title.as_str()), ("gpqa_diamond-rec1", "gpqa_diamond question rec1"));
        assert_eq!(f.topic, "benchmark gpqa_diamond, Arithmetic");
        let jl = "{\"problem\":\"Find x.\",\"answer\":\"7\",\"unique_id\":\"m1\"}\n{\"nothing\":1}\n";
        let r = rows_of("math500.jsonl", jl);
        assert_eq!(question_fact("math500", 0, &r[0], "", "").unwrap().text, "Question: Find x.\nAnswer: 7");
        assert!(question_fact("math500", 1, &r[1], "", "").is_none());
        let viewer = r#"{"rows":[{"row_idx":0,"row":{"question":"Q?","answer":3}}]}"#;
        assert_eq!(question_fact("aime", 0, &rows_of("aime.json", viewer)[0], "", "").unwrap().text, "Question: Q?\nAnswer: 3");
    }

    #[test]
    fn the_newest_zim_in_a_listing_is_picked() {
        let l = r#"<a href="wikipedia_en_physics_nopic_2026-06.zim">x</a> <a href="wikipedia_en_physics_nopic_2026-10.zim">y</a> <a href="wikipedia_en_physics_maxi_2026-11.zim">z</a> wikipedia_en_physics_nopic_2026-10.zim.torrent"#;
        assert_eq!(newest_in_listing(l, "wikipedia_en_physics_nopic").as_deref(), Some("wikipedia_en_physics_nopic_2026-10.zim"));
        assert!(newest_in_listing(l, "wikipedia_en_chemistry_nopic").is_none());
    }

    /// A tiny ZIM file written by hand: two HTML articles in one zstd... no: one uncompressed cluster, one redirect.
    fn tiny_zim(path: &Path) {
        let mimes = b"text/html\0image/png\0\0".to_vec();
        let blobs: Vec<&[u8]> = vec![b"<h1>Argon</h1><p>Argon is a noble gas.</p><h2>References</h2><p>x</p>", b"<p>Xenon is heavier.</p>"];
        // Cluster: info byte 1 (none), then 3 u32 offsets and the blobs.
        let mut cl = vec![1u8];
        let mut off = 12u32;
        let mut data = Vec::new();
        for b in &blobs {
            cl.extend_from_slice(&off.to_le_bytes());
            off += b.len() as u32;
            data.extend_from_slice(b);
        }
        cl.extend_from_slice(&off.to_le_bytes());
        cl.extend_from_slice(&data);
        let entry = |mime: u16, ns: u8, a: u32, b: u32, path: &str, title: &str| {
            let mut e = Vec::new();
            e.extend_from_slice(&mime.to_le_bytes());
            e.push(0);
            e.push(ns);
            e.extend_from_slice(&0u32.to_le_bytes());
            e.extend_from_slice(&a.to_le_bytes());
            if mime != 0xffff {
                e.extend_from_slice(&b.to_le_bytes());
            }
            e.extend_from_slice(path.as_bytes());
            e.push(0);
            e.extend_from_slice(title.as_bytes());
            e.push(0);
            e
        };
        let ents = [entry(0, b'C', 0, 0, "Argon", "Argon"), entry(0, b'C', 0, 1, "Xenon", ""), entry(0xffff, b'C', 0, 0, "Ar", "Ar"), entry(1, b'C', 0, 0, "pic.png", "")];
        let mime_pos = 80u64;
        let mut body = mimes.clone();
        let mut ent_pos = Vec::new();
        for e in &ents {
            ent_pos.push(mime_pos + body.len() as u64);
            body.extend_from_slice(e);
        }
        let path_ptr = mime_pos + body.len() as u64;
        for p in &ent_pos {
            body.extend_from_slice(&p.to_le_bytes());
        }
        let cluster_ptr = mime_pos + body.len() as u64;
        let cluster_at = cluster_ptr + 8;
        body.extend_from_slice(&cluster_at.to_le_bytes());
        body.extend_from_slice(&cl);
        let checksum = mime_pos + body.len() as u64;
        let mut h = vec![0u8; 80];
        h[0..4].copy_from_slice(&72_173_914u32.to_le_bytes());
        h[4..6].copy_from_slice(&6u16.to_le_bytes());
        h[24..28].copy_from_slice(&(ents.len() as u32).to_le_bytes());
        h[28..32].copy_from_slice(&1u32.to_le_bytes());
        h[32..40].copy_from_slice(&path_ptr.to_le_bytes());
        h[48..56].copy_from_slice(&cluster_ptr.to_le_bytes());
        h[56..64].copy_from_slice(&mime_pos.to_le_bytes());
        h[72..80].copy_from_slice(&checksum.to_le_bytes());
        h.extend_from_slice(&body);
        h.extend_from_slice(&[0u8; 16]);
        std::fs::write(path, h).unwrap();
    }

    #[test]
    fn a_zim_file_gives_its_html_articles_without_references() {
        let d = tmp("zim");
        let z = d.join("t.zim");
        tiny_zim(&z);
        let mut seen = Vec::new();
        assert_eq!(zim_articles(&z, &mut |t, p, h| seen.push((t.to_string(), p.to_string(), h.to_string()))).unwrap(), 2);
        assert_eq!(seen[0].0, "Argon");
        assert_eq!(seen[1].0, "Xenon", "an empty title is the path");
        let it = json!({ "id": "wp-phys", "topic": "physics", "credit": "Wikipedia" });
        let v = collect(|add| { read_item("zim", &z, &it, "CC BY-SA 4.0", add).unwrap(); });
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].title.as_str(), v[0].text.as_str()), ("Argon", "Argon is a noble gas."));
        assert_eq!(v[0].source, "Wikipedia (Argon)");
        assert!(zim_articles(&d.join("missing.zim"), &mut |_, _, _| {}).is_err());
        std::fs::write(d.join("bad.zim"), b"not a zim at all, just some words here for length..........................................").unwrap();
        assert!(zim_articles(&d.join("bad.zim"), &mut |_, _, _| {}).unwrap_err().contains("not a ZIM"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn zstd_clusters_are_read() {
        // A zstd frame holding the cluster body, made with the encoder in ruzstd.
        let mut body = Vec::new();
        for o in [8u32, 13] {
            body.extend_from_slice(&o.to_le_bytes());
        }
        body.extend_from_slice(b"hello");
        let packed = ruzstd::encoding::compress_to_vec(&body[..], ruzstd::encoding::CompressionLevel::Fastest);
        let mut raw = vec![5u8];
        raw.extend_from_slice(&packed);
        assert_eq!(cluster_blobs(&raw).unwrap(), vec![b"hello".to_vec()]);
        assert!(cluster_blobs(&[9u8, 0]).is_err());
    }

    #[test]
    fn entities_never_cut_a_character() {
        // Models' crash (8 Dec 2026): a fixed 12-byte window after '&' landed inside a multi-byte character.
        assert_eq!(entities("&amp; é"), "& é");
        assert_eq!(entities("&amp;amp;日本"), "&amp;日本");
        assert_eq!(entities("AT&T 日本語の説明です"), "AT&T 日本語の説明です");
        assert_eq!(entities("&é日本語;"), "&é日本語;");
        for n in 0..16 {
            let s = format!("{}&{}", "x".repeat(n), "é日".repeat(8));
            assert_eq!(entities(&s), s);
        }
        assert_eq!(html_text("<p>caf&eacute; &amp; 日本&#26085;</p>").trim(), "caf&eacute; & 日本日");
    }

    #[test]
    fn a_folder_of_books_and_a_folder_of_benchmark_sets() {
        let d = tmp("folder");
        std::fs::write(d.join("Thermo_Notes.md"), "# Second law\n\nEntropy never decreases.\n").unwrap();
        std::fs::write(d.join("page.html"), "<h1>Optics</h1><p>Light bends.</p>").unwrap();
        std::fs::write(d.join("picture.png"), "x").unwrap();
        std::fs::create_dir_all(d.join(".hidden")).unwrap();
        std::fs::write(d.join(".hidden").join("x.txt"), "secret").unwrap();
        std::fs::write(d.join("broken.pdf"), "not a pdf").unwrap();
        std::fs::write(d.join("set.jsonl"), "{\"question\":\"Q\",\"answer\":\"A\"}\n").unwrap();
        let mut v = Vec::new();
        let (read, problems) = read_folder(&d, false, "yours", &mut |x| v.push(x));
        assert_eq!(read, 2, "{problems:?}");
        assert!(problems.iter().any(|p| p.starts_with("broken.pdf: the PDF could not be read")), "{problems:?}");
        assert!(v.iter().any(|f| f.title == "Thermo Notes: Second law" && f.text == "Entropy never decreases."));
        assert!(v.iter().all(|f| f.text != "secret" && !f.text.contains("\"question\"")));
        let mut q = Vec::new();
        let (read, _) = read_folder(&d, true, "terms", &mut |x| q.push(x));
        assert_eq!(read, 1);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].text, "Question: Q\nAnswer: A");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_zip_source_reads_only_the_files_it_names() {
        let d = tmp("zip");
        // A stored (not deflated) zip written by hand: two files.
        let files: Vec<(&str, &[u8])> = vec![("book/modules/m1/index.cnxml", b"<document><title>Waves</title><content><para>A wave carries energy.</para></content></document>"), ("book/media/x.txt", b"skip me"), ("course/pages/l1/index.html", b"<html><body><h1>Lecture 1</h1><p>Momentum is conserved.</p></body></html>"), ("course/static/notes.pdf", b"%PDF-1.4 not really a pdf")];
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in &files {
            let at = out.len() as u32;
            let crc = crate::zip::crc32(data);
            let mut h = vec![0x50, 0x4b, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&h);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            let mut c = vec![0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            c.extend_from_slice(&crc.to_le_bytes());
            c.extend_from_slice(&(data.len() as u32).to_le_bytes());
            c.extend_from_slice(&(data.len() as u32).to_le_bytes());
            c.extend_from_slice(&(name.len() as u16).to_le_bytes());
            c.extend_from_slice(&[0; 12]);
            c.extend_from_slice(&at.to_le_bytes());
            c.extend_from_slice(name.as_bytes());
            central.extend_from_slice(&c);
        }
        let cd_at = out.len() as u32;
        out.extend_from_slice(&central);
        let mut end = vec![0x50, 0x4b, 5, 6, 0, 0, 0, 0];
        end.extend_from_slice(&(files.len() as u16).to_le_bytes());
        end.extend_from_slice(&(files.len() as u16).to_le_bytes());
        end.extend_from_slice(&(central.len() as u32).to_le_bytes());
        end.extend_from_slice(&cd_at.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&end);
        let z = d.join("b.zip");
        std::fs::write(&z, out).unwrap();
        let it = json!({ "id": "os", "title": "University Physics", "take": ["/modules/"], "ext": [".cnxml"], "credit": "OpenStax" });
        let v = collect(|add| { read_item("zip", &z, &it, "CC BY 4.0", add).unwrap(); });
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].title.as_str(), v[0].text.as_str()), ("University Physics: Waves", "A wave carries energy."));
        // A course zip: its pages are read, and a PDF that can't be read is skipped without stopping the rest.
        let ocw = json!({ "id": "ocw", "title": "MIT 8.01", "ext": [".html", ".pdf"], "credit": "MIT OpenCourseWare" });
        let v = collect(|add| { read_item("zip", &z, &ocw, "CC BY-NC-SA 4.0", add).unwrap(); });
        assert_eq!(v.len(), 1, "{:?}", v.iter().map(|f| &f.title).collect::<Vec<_>>());
        assert!(v[0].text.contains("Momentum is conserved."), "{}", v[0].text);
        // A lone PDF that can't be read is an error for that item, never a crash.
        let bad = d.join("bad.pdf");
        std::fs::write(&bad, b"%PDF-1.4 broken").unwrap();
        assert!(read_item("pdf", &bad, &json!({ "id": "npg", "title": "Guide" }), "public domain", &mut |_| {}).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
