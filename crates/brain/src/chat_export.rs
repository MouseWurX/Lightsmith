// Saving a chat as a file (chat-files.js saveChat, GET /api/chats/save?id=&as=md|json|pdf; "Export and import chats",
// off unless switched on): Markdown, JSON, or plain PDF pages made here with nothing installed (Helvetica, which every
// reader has). Bringing chats in (POST /api/chats/look, /bring-in) and sharing stay Node's: they write.

use crate::chats::{self, chat_ids, said, spoken, whole_chat};
use crate::days;
use crate::files::encode_uri_component;
use crate::js;
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Value};

pub const OFF: &str = "Saving and bringing in chats is off. Turn on \"Export and import chats\" in Settings, How Bob works.";

/// One message as it is saved.
pub struct Msg {
    pub role: String,
    pub at: Value,
    pub text: String,
    /// (kind, name) of each picture, sound or file it carried.
    pub media: Option<Vec<(Value, String)>>,
}

pub struct Chat {
    pub title: String,
    pub messages: Vec<Msg>,
}

/// decodeURIComponent, or None where Node throws "URI malformed".
pub(crate) fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(s.get(i + 1..i + 3).and_then(|x| u8::from_str_radix(x, 16).ok())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// chat-files.js chatForSaving: what a chat says, oldest first, without tool calls, tool results and forgotten lines.
pub fn chat_for_saving(b: &Brain, id: &str) -> Result<Chat, String> {
    let all = whole_chat(b, id).map_err(|_| chats::LOCKED.to_string())?;
    let refs: Vec<&Value> = all.iter().collect();
    let title = chats::chat_title(&refs);
    let mut messages = vec![];
    for m in spoken(&all).into_iter().filter(|m| !js::truthy(m.get("forgotten"))) {
        let media = match m.get("media") {
            Some(Value::Array(a)) if !a.is_empty() => {
                let mut list = vec![];
                for x in a {
                    let name = if js::truthy(x.get("name")) {
                        js::string(x.get("name"))
                    } else {
                        let url = if js::truthy(x.get("url")) { js::string(x.get("url")) } else { String::new() };
                        let last = url.rsplit('/').next().unwrap_or("").to_string();
                        decode_uri_component(&last).ok_or("URI malformed")?
                    };
                    list.push((x.get("kind").cloned().unwrap_or(Value::Null), name));
                }
                Some(list)
            }
            Some(Value::Array(_)) | None | Some(Value::Null) => None,
            Some(_) => return Err("not ported yet: media saved in a shape Bob doesn't write".into()),
        };
        let at = if js::truthy(m.get("at")) { m["at"].clone() } else { json!(0) };
        messages.push(Msg { role: js::string_or_empty(m.get("role")), at, text: said(m), media });
    }
    Ok(Chat { title, messages })
}

/// A message's time as milliseconds (new Date(at)): a number as it is, a text read as Date.parse reads it.
fn ms_of(m: &Machine, v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => crate::everyday::date_parse(m, s),
        Value::Bool(b) => *b as i32 as f64,
        Value::Null => 0.0,
        _ => f64::NAN,
    }
}

/// chat-files.js stamp: "YYYY-MM-DD HH:MM" on the computer's own clock, "" for no time.
pub(crate) fn stamp(m: &Machine, v: &Value) -> String {
    if !js::truthy(Some(v)) {
        return String::new();
    }
    let ms = ms_of(m, v);
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return "NaN-NaN-NaN NaN:NaN".into();
    }
    let l = days::local(m, ms.trunc() as i64);
    format!("{} {:02}:{:02}", days::ymd(&l), l.h, l.mi)
}

/// chat-files.js fileNameFor: "Bob chat - <title> - <day>.<ext>", safe on every system.
pub fn file_name_for(chat: &Chat, ext: &str, m: &Machine, now: f64) -> String {
    let title = if chat.title.is_empty() { "chat".to_string() } else { chat.title.clone() };
    let table = &crate::voice::tables()["fileNfkd"];
    let mut d = String::new();
    for c in title.chars() {
        let mut b = [0u8; 4];
        match table.get(&*c.encode_utf8(&mut b)).and_then(Value::as_str) {
            Some(x) => d.push_str(x),
            None => d.push(c),
        }
    }
    let keep = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '.' | ',' | '\'' | '(' | ')' | '-');
    let mut t = String::new();
    let mut gap = false;
    for c in d.chars() {
        if keep(c) {
            t.push(c);
            gap = false;
        } else if !gap {
            t.push(' ');
            gap = true;
        }
    }
    let t = chats::js::squash(&t);
    let t = chats::js::cut(chats::js::trim(&t), 50);
    let t = t.trim_end_matches([' ', '.']);
    let t = if t.is_empty() { "chat" } else { t };
    format!("Bob chat - {t} - {}.{ext}", js::slice(&stamp(m, &js::num(now)), 10))
}

/// chat-files.js toMarkdown.
pub fn to_markdown(chat: &Chat, m: &Machine, now: f64) -> String {
    let n = chat.messages.len();
    let mut lines = vec![format!("# {}", chat.title.replace('\n', " ")), String::new(), format!("_Saved from Bob on {}. {n} message{}._", stamp(m, &js::num(now)), if n == 1 { "" } else { "s" }), String::new()];
    for x in &chat.messages {
        let when = stamp(m, &x.at);
        lines.push("---".into());
        lines.push(String::new());
        lines.push(format!("### {}{}", if x.role == "user" { "You" } else { "Bob" }, if js::truthy(Some(&x.at)) { format!(" · {when}") } else { String::new() }));
        lines.push(String::new());
        lines.push(chats::js::trim(&x.text).to_string());
        for (kind, name) in x.media.iter().flatten() {
            lines.push(String::new());
            lines.push(format!("_({}: {name})_", if js::truthy(Some(kind)) { js::string(Some(kind)) } else { "file".into() }));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

/// new Date(v).toISOString(), or Node's RangeError.
fn iso(m: &Machine, v: &Value) -> Result<String, String> {
    let ms = ms_of(m, v);
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return Err("Invalid time value".into());
    }
    Ok(js::iso_time(ms.trunc()))
}

/// chat-files.js toJson.
pub fn to_json(chat: &Chat, m: &Machine, now: f64) -> Result<String, String> {
    let started = match chat.messages.first() {
        Some(x) if js::truthy(Some(&x.at)) => json!(iso(m, &x.at)?),
        _ => Value::Null,
    };
    let mut msgs = vec![];
    for x in &chat.messages {
        let mut o = serde_json::Map::new();
        o.insert("role".into(), json!(x.role));
        o.insert("at".into(), if js::truthy(Some(&x.at)) { json!(iso(m, &x.at)?) } else { Value::Null });
        o.insert("content".into(), json!(x.text));
        if let Some(media) = &x.media {
            o.insert("media".into(), json!(media.iter().map(|(k, n)| json!({ "kind": k, "name": n })).collect::<Vec<_>>()));
        }
        msgs.push(Value::Object(o));
    }
    let v = json!({ "bob": "chat", "version": 1, "title": chat.title, "saved": js::iso_time(now), "started": started, "messages": msgs });
    Ok(serde_json::to_string_pretty(&v).unwrap_or_default())
}

// ---------------------------------------------------------------- PDF

/// Helvetica's widths (thousandths of the size) for the printable ASCII letters; anything else is 556.
fn width_of_byte(b: u8) -> u32 {
    const W: [u16; 95] = [
        278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // space to /
        556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // digits: not in Bob's table, so 556
        278, 278, 584, 584, 584, 556, 1015, // : to @
        667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // A to Z
        278, 278, 278, 469, 556, 333, // [ to `
        556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, // a to z
        334, 260, 334, 584, // { to ~
    ];
    if (32..127).contains(&b) {
        W[(b - 32) as usize] as u32
    } else {
        556
    }
}

fn width_of(bytes: &[u8], size: f64) -> f64 {
    bytes.iter().map(|b| width_of_byte(*b) as f64).sum::<f64>() * size / 1000.0
}

/// Characters that would change under NFC (combining marks, conjoining Hangul): Rust carries no composition tables, so
/// a PDF of a chat holding them is not ported yet.
pub fn needs_nfc(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x300..=0x36f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f | 0x1100..=0x11ff | 0x3099 | 0x309a | 0x0900..=0x0dff | 0x0f00..=0x0fff | 0x1b00..=0x1b7f | 0x2000..=0x2001 | 0x2126 | 0x212a | 0x212b | 0x2329 | 0x232a | 0xf900..=0xfaff | 0x2f800..=0x2fa1f))
}

/// chat-files.js pdfBytes: one line as the bytes the PDF's font knows (Windows-1252); emoji left out, any other letter
/// as "?".
pub fn pdf_bytes(s: &str) -> Vec<u8> {
    let mut out = vec![];
    for ch in s.chars() {
        let sub = match ch {
            '→' => Some("->"),
            '←' => Some("<-"),
            '✓' | '✔' => Some("v"),
            '✗' => Some("x"),
            '★' | '☆' => Some("*"),
            '\t' => Some("    "),
            _ => None,
        };
        if let Some(sub) = sub {
            out.extend(sub.bytes());
            continue;
        }
        let cp = ch as u32;
        let win = match ch {
            '€' => Some(0x80),
            '‚' => Some(0x82),
            '„' => Some(0x84),
            '…' => Some(0x85),
            '•' => Some(0x95),
            '‘' => Some(0x91),
            '’' => Some(0x92),
            '“' => Some(0x93),
            '”' => Some(0x94),
            '–' => Some(0x96),
            '—' => Some(0x97),
            '™' => Some(0x99),
            _ => None,
        };
        if (32..127).contains(&cp) || (160..=255).contains(&cp) {
            out.push(cp as u8);
        } else if let Some(w) = win {
            out.push(w);
        } else if cp > 0xffff || (0x2190..=0x2bff).contains(&cp) || (0xfe00..=0xfe0f).contains(&cp) || cp == 0x200d {
            continue;
        } else if cp >= 32 {
            out.push(b'?');
        }
    }
    out
}

fn trim_end(b: &[u8]) -> Vec<u8> {
    let mut x = b.to_vec();
    while x.last() == Some(&32) {
        x.pop();
    }
    x
}

/// `s.split(/(\s+)/)` without the empty pieces: words and the runs of space between them, in order.
fn words_and_spaces(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    let mut cur_space = false;
    for c in s.chars() {
        let sp = js::is_js_space(c);
        if !cur.is_empty() && sp != cur_space {
            out.push(std::mem::take(&mut cur));
        }
        cur_space = sp;
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// chat-files.js wrap: lines that fit the page width; a word too long for a line is cut.
pub fn wrap(text: &str, max_w: f64, size: f64) -> Vec<Vec<u8>> {
    let mut out = vec![];
    for para in text.replace("\r\n", "\n").split('\n') {
        let mut line: Vec<u8> = vec![];
        for w in words_and_spaces(para) {
            let b = pdf_bytes(&w);
            let mut with = line.clone();
            with.extend(&b);
            if width_of(&with, size) <= max_w {
                line = with;
                continue;
            }
            if !line.is_empty() {
                out.push(trim_end(&line));
                line = vec![];
            }
            if w.chars().all(js::is_js_space) {
                continue;
            }
            let mut rest = b;
            while width_of(&rest, size) > max_w {
                let mut n = rest.len();
                while n > 1 && width_of(&rest[..n], size) > max_w {
                    n -= 1;
                }
                out.push(rest[..n].to_vec());
                rest = rest[n..].to_vec();
            }
            line = rest;
        }
        out.push(trim_end(&line));
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    format!("<{}>", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// chat-files.js plainForPaper: bold and code marks go, headings and lists stay as words.
pub(crate) fn plain_for_paper(s: &str) -> String {
    use std::sync::OnceLock;
    static RES: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            (r"\*\*([^\n\r  ]+?)\*\*", "$1"),
            (r"__([^\n\r  ]+?)__", "$1"),
            (r"`{3}[A-Za-z0-9_-]*\n?", ""),
            (r"`([^`]+)`", "$1"),
            (r"(?m)^#{1,6}\s+", ""),
            (r"!\[([^\]]*)\]\([^)]*\)", "[$1]"),
            (r"\[([^\]]+)\]\(([^)]+)\)", "$1 ($2)"),
        ]
        .into_iter()
        .map(|(p, r)| (regex::Regex::new(p).unwrap(), r))
        .collect()
    });
    let mut t = s.to_string();
    for (re, rep) in res {
        t = re.replace_all(&t, *rep).into_owned();
    }
    t
}

fn n(v: f64) -> String {
    js::num_text(v)
}

/// chat-files.js toPdf: Letter pages, 3/4 inch margins, the title, when it was saved, then each message.
pub fn to_pdf(chat: &Chat, m: &Machine, now: f64) -> Result<Vec<u8>, String> {
    if needs_nfc(&chat.title) || chat.messages.iter().any(|x| needs_nfc(&x.text) || x.media.iter().flatten().any(|(k, n)| needs_nfc(n) || needs_nfc(&js::string(Some(k))))) {
        return Err("not ported yet: a PDF of words with combining marks (Unicode composition)".into());
    }
    let (pw, ph, mg, size, lead) = (612.0, 792.0, 54.0, 10.5, 14.0);
    let max_w = pw - 2.0 * mg;
    // (bytes, font, size, lead) or a gap.
    enum It {
        Line(Vec<u8>, &'static str, f64, f64),
        Gap(f64),
    }
    let mut items = vec![];
    for b in wrap(&chat.title.replace('\n', " "), max_w, 16.0) {
        items.push(It::Line(b, "F2", 16.0, 20.0));
    }
    let k = chat.messages.len();
    items.push(It::Line(pdf_bytes(&format!("Saved from Bob on {}. {k} message{}.", stamp(m, &js::num(now)), if k == 1 { "" } else { "s" })), "F1", 9.0, 18.0));
    for x in &chat.messages {
        items.push(It::Gap(8.0));
        let who = format!("{}{}", if x.role == "user" { "You" } else { "Bob" }, if js::truthy(Some(&x.at)) { format!("  ·  {}", stamp(m, &x.at)) } else { String::new() });
        items.push(It::Line(pdf_bytes(&who), "F2", 10.5, 15.0));
        let mut body = plain_for_paper(&x.text);
        for (kind, name) in x.media.iter().flatten() {
            body.push_str(&format!("\n({}: {name})", if js::truthy(Some(kind)) { js::string(Some(kind)) } else { "file".into() }));
        }
        for b in wrap(&body, max_w, size) {
            items.push(It::Line(b, "F1", size, lead));
        }
    }
    let mut pages: Vec<Vec<String>> = vec![];
    let mut ops: Vec<String> = vec![];
    let mut y = ph - mg;
    for it in items {
        match it {
            It::Gap(g) => y -= g,
            It::Line(bytes, font, sz, ld) => {
                if y - ld < mg {
                    if !ops.is_empty() {
                        pages.push(std::mem::take(&mut ops));
                    }
                    y = ph - mg;
                }
                y -= ld;
                if !bytes.is_empty() {
                    ops.push(format!("BT /{font} {} Tf {} {} Td {} Tj ET", n(sz), n(mg), crate::everyday::to_fixed(y, 1), hex(&bytes)));
                }
            }
        }
    }
    if !ops.is_empty() {
        pages.push(ops);
    }
    if pages.is_empty() {
        pages.push(vec![]);
    }
    let total = pages.len();
    for (i, p) in pages.iter_mut().enumerate() {
        p.push(format!("BT /F1 8 Tf {} {} Td {} Tj ET", n(pw - mg - 40.0), n(mg / 2.0), hex(&pdf_bytes(&format!("{} of {total}", i + 1)))));
    }
    let mut objs: Vec<String> = vec![];
    let kids = (0..total).map(|i| format!("{} 0 R", 5 + i * 2)).collect::<Vec<_>>().join(" ");
    objs.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    objs.push(format!("<< /Type /Pages /Kids [{kids}] /Count {total} >>"));
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into());
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".into());
    for (i, p) in pages.iter().enumerate() {
        let content = p.join("\n");
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>", n(pw), n(ph), 6 + i * 2));
        objs.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
    }
    objs.push(format!("<< /Title {} /Producer (Bob) >>", hex(&pdf_bytes(&js::slice(&chat.title, 120)))));
    // Everything above is ASCII, so its bytes are its characters (Node writes the file as latin1).
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n{}", objs.len() + 1, offs.iter().map(|o| format!("{o:010} 00000 n \n")).collect::<String>()).bytes());
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info {} 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1, objs.len()).bytes());
    Ok(out)
}

/// GET /api/chats/save?id=&as=md|json|pdf: one chat as a file to download. Works from the phone too.
pub fn get_save(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if cfg.get("chatFiles") != Some(&Value::Bool(true)) {
        return Reply::err(403, OFF);
    }
    let fmt = c.q("as").filter(|s| !s.is_empty()).unwrap_or("md");
    let id = chats::safe_id(c.q("id").unwrap_or(""));
    if !chat_ids(b).contains(&id) {
        return Reply::err(404, "No such chat.");
    }
    let chat = match chat_for_saving(b, &id) {
        Ok(x) => x,
        Err(e) if e.starts_with("not ported yet") => return Reply::err(501, &e),
        Err(e) => return Reply::err(500, &e),
    };
    let now = js::now_ms();
    let m = &b.machine;
    let made = match fmt {
        "json" => to_json(&chat, m, now).map(|t| (file_name_for(&chat, "json", m, now), "application/json; charset=utf-8", t.into_bytes())),
        "pdf" => to_pdf(&chat, m, now).map(|p| (file_name_for(&chat, "pdf", m, now), "application/pdf", p)),
        _ => Ok((file_name_for(&chat, "md", m, now), "text/markdown; charset=utf-8", to_markdown(&chat, m, now).into_bytes())),
    };
    match made {
        Ok((name, ty, body)) => {
            let disp = format!("attachment; filename=\"{}\"; filename*=UTF-8''{}", name.replace('"', ""), encode_uri_component(&name));
            Reply::bytes(200, ty, body).header("content-disposition", &disp)
        }
        Err(e) if e.starts_with("not ported yet") => Reply::err(501, &e),
        Err(e) => Reply::err(500, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_letters_are_windows_1252_with_emoji_left_out() {
        assert_eq!(pdf_bytes("a→é€😀\u{2194}x\u{1}ж"), b"a->\xe9\x80x?".to_vec());
        assert_eq!(pdf_bytes("\t·"), b"    \xb7".to_vec());
    }

    #[test]
    fn long_words_are_cut_and_lines_wrap_at_spaces() {
        let w = wrap("aaaa bbbb", 30.0, 10.0);
        assert_eq!(w, vec![b"aaaa".to_vec(), b"bbbb".to_vec()]);
        let w = wrap("mmmmmmmm", 20.0, 10.0);
        assert_eq!(w, vec![b"mm".to_vec(), b"mm".to_vec(), b"mm".to_vec(), b"mm".to_vec()]);
        assert_eq!(wrap("", 20.0, 10.0), vec![Vec::<u8>::new()]);
    }

    #[test]
    fn file_names_are_safe_everywhere() {
        let mut m = Machine::test();
        m.time_zone = "UTC".into();
        m.local_offset = |_| 0;
        let chat = |title: &str| Chat { title: title.into(), messages: vec![] };
        assert_eq!(file_name_for(&chat("Draw my cat: \"Tabby\" / 2"), "md", &m, 1.7e12), "Bob chat - Draw my cat Tabby 2 - 2023-11-14.md");
        assert_eq!(file_name_for(&chat("..."), "json", &m, 1.7e12), "Bob chat - chat - 2023-11-14.json");
    }

    #[test]
    fn paper_loses_markdown_marks() {
        assert_eq!(plain_for_paper("## Hi **there** `x` [a](b) ![p](q)\n```rs\ncode```"), "Hi there x a (b) [p]\ncode");
    }
}
