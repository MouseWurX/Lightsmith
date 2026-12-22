// What a music, video or photo file says about itself, read straight from the file, for Sort and rename
// (Bob's media-tags.js). Only the small parts that hold the words are read, never the whole file. Music: ID3 (mp3),
// FLAC, Ogg Vorbis and Opus, and MP4/M4A tags. Videos: MP4/M4V tags (TV show, season, episode) and the name.
// Photos: the date taken (EXIF in JPEG), or the file's date. Nothing here ever changes a file.

use crate::agent::jsre;
use serde_json::{json, Map, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

fn read_at(f: &mut File, pos: u64, len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len];
    if f.seek(SeekFrom::Start(pos)).is_err() {
        return Vec::new();
    }
    let mut n = 0;
    while n < len {
        match f.read(&mut b[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    b.truncate(n);
    b
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

fn be(b: &[u8]) -> u64 {
    b.iter().fold(0u64, |a, &x| (a << 8) | x as u64)
}

fn le32(b: &[u8], o: usize) -> Option<usize> {
    b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize)
}

// ---- ID3v2 (and ID3v1 at the end) ----
fn id3_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "TIT2" | "TT2" => "title",
        "TPE1" | "TP1" => "artist",
        "TPE2" | "TP2" => "albumartist",
        "TALB" | "TAL" => "album",
        "TRCK" | "TRK" => "track",
        "TPOS" | "TPA" => "disc",
        "TYER" | "TYE" | "TDRC" | "TDOR" => "year",
        "TCON" | "TCO" => "genre",
        _ => return None,
    })
}

fn id3_text(buf: &[u8]) -> String {
    if buf.is_empty() {
        return String::new();
    }
    let (enc, b) = (buf[0], &buf[1..]);
    let s = if enc == 1 || enc == 2 {
        let (mut le, mut i) = (enc == 1, 0);
        if enc == 1 && b.len() >= 2 {
            if b[0] == 0xfe && b[1] == 0xff {
                le = false;
                i = 2;
            } else if b[0] == 0xff && b[1] == 0xfe {
                le = true;
                i = 2;
            }
        }
        let body = &b[i..i + ((b.len() - i) & !1)];
        let units: Vec<u16> = body.chunks(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&units)
    } else if enc == 3 {
        String::from_utf8_lossy(b).into_owned()
    } else {
        latin1(b)
    };
    s.split('\0').find(|x| !x.is_empty()).map(|x| x.trim().to_string()).unwrap_or_default()
}

fn syncsafe(b: &[u8], o: usize) -> u64 {
    ((b[o] as u64 & 0x7f) << 21) | ((b[o + 1] as u64 & 0x7f) << 14) | ((b[o + 2] as u64 & 0x7f) << 7) | (b[o + 3] as u64 & 0x7f)
}

fn id3v2(f: &mut File, size: u64) -> Option<Map<String, Value>> {
    let head = read_at(f, 0, 10);
    if head.len() < 10 || &head[0..3] != b"ID3" {
        return None;
    }
    let (ver, flags, total) = (head[3], head[5], syncsafe(&head, 6));
    let mut out = Map::new();
    let mut pos = 10u64;
    let end = (10 + total).min(size);
    // The whole tag is read only when it is "unsynchronised" (rare); otherwise frame by frame, skipping pictures.
    let tag: Option<Vec<u8>> = (flags & 0x80 != 0 && ver < 4).then(|| {
        let raw = read_at(f, 10, total.min(16_000_000) as usize);
        let mut bytes = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            bytes.push(raw[i]);
            if raw[i] == 0xff && raw.get(i + 1) == Some(&0) {
                i += 1;
            }
            i += 1;
        }
        bytes
    });
    let get = |f: &mut File, p: u64, n: usize| -> Vec<u8> {
        match &tag {
            Some(t) => {
                let a = (p - 10) as usize;
                t.get(a.min(t.len())..(a + n).min(t.len())).unwrap_or(&[]).to_vec()
            }
            None => read_at(f, p, n),
        }
    };
    if flags & 0x40 != 0 {
        let x = get(f, pos, 4);
        if x.len() < 4 {
            return Some(out);
        }
        pos += if ver == 4 { syncsafe(&x, 0) } else { be(&x) + 4 };
    }
    let hl: u64 = if ver == 2 { 6 } else { 10 };
    for _ in 0..400 {
        if pos + hl > end {
            break;
        }
        let fh = get(f, pos, hl as usize);
        if (fh.len() as u64) < hl || fh[0] == 0 {
            break;
        }
        let id = latin1(&fh[0..if ver == 2 { 3 } else { 4 }]);
        let len = if ver == 2 { be(&fh[3..6]) } else if ver == 4 { syncsafe(&fh, 4) } else { be(&fh[4..8]) };
        if !(id.len() >= 3 && id.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())) || len == 0 || pos + hl + len > end {
            break;
        }
        if let Some(key) = id3_key(&id) {
            if len < 4096 && !out.contains_key(key) {
                let v = id3_text(&get(f, pos + hl, len as usize));
                if !v.is_empty() {
                    out.insert(key.into(), json!(v));
                }
            }
        }
        pos += hl + len;
    }
    Some(out)
}

fn id3v1(f: &mut File, size: u64) -> Option<Map<String, Value>> {
    if size < 128 {
        return None;
    }
    let b = read_at(f, size - 128, 128);
    if b.len() < 128 || &b[0..3] != b"TAG" {
        return None;
    }
    let t = |a: usize, z: usize| {
        let s = latin1(&b[a..z]);
        s.split('\0').next().unwrap_or("").trim().to_string()
    };
    let mut out = Map::new();
    out.insert("title".into(), json!(t(3, 33)));
    out.insert("artist".into(), json!(t(33, 63)));
    out.insert("album".into(), json!(t(63, 93)));
    out.insert("year".into(), json!(t(93, 97)));
    if b[125] == 0 && b[126] != 0 {
        out.insert("track".into(), json!(b[126].to_string()));
    }
    Some(out)
}

// ---- Vorbis comments (FLAC, Ogg Vorbis, Opus) ----
fn vorbis_key(k: &str) -> Option<&'static str> {
    Some(match k {
        "TITLE" => "title",
        "ARTIST" => "artist",
        "ALBUMARTIST" | "ALBUM ARTIST" => "albumartist",
        "ALBUM" => "album",
        "TRACKNUMBER" => "track",
        "DISCNUMBER" => "disc",
        "DATE" | "YEAR" => "year",
        "GENRE" => "genre",
        _ => return None,
    })
}

fn vorbis_comments(b: &[u8]) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(vlen) = le32(b, 0) else { return out };
    let mut o = 4 + vlen;
    let Some(n) = le32(b, o) else { return out };
    o += 4;
    for _ in 0..n.min(500) {
        let Some(len) = le32(b, o) else { break };
        o += 4;
        let s = String::from_utf8_lossy(&b[o.min(b.len())..(o + len).min(b.len())]).into_owned();
        o += len;
        let (k, v) = match s.find('=') {
            Some(eq) => (&s[..eq], &s[eq + 1..]),
            None => (&s[..s.len().saturating_sub(1)], s.as_str()),
        };
        if let Some(key) = vorbis_key(&k.to_uppercase()) {
            if !out.contains_key(key) {
                out.insert(key.into(), json!(v.trim()));
            }
        }
    }
    out
}

fn flac(f: &mut File, size: u64) -> Option<Map<String, Value>> {
    if read_at(f, 0, 4) != b"fLaC" {
        return None;
    }
    let mut pos = 4u64;
    for _ in 0..64 {
        if pos + 4 > size {
            break;
        }
        let h = read_at(f, pos, 4);
        if h.len() < 4 {
            break;
        }
        let (last, kind, len) = (h[0] & 0x80, h[0] & 0x7f, be(&h[1..4]));
        if kind == 4 {
            return Some(vorbis_comments(&read_at(f, pos + 4, len.min(1_000_000) as usize)));
        }
        if last != 0 {
            break;
        }
        pos += 4 + len;
    }
    Some(Map::new())
}

/// Ogg: the second packet is the comment one ("\x03vorbis" or "OpusTags"). Pages are joined so long comments work.
fn ogg(f: &mut File, size: u64) -> Option<Map<String, Value>> {
    if read_at(f, 0, 4) != b"OggS" {
        return None;
    }
    let (mut pos, mut packet, mut packets) = (0u64, Vec::<u8>::new(), 0);
    for _ in 0..200 {
        if pos + 27 > size {
            break;
        }
        let h = read_at(f, pos, 27);
        if h.len() < 27 || &h[0..4] != b"OggS" {
            break;
        }
        let segs = read_at(f, pos + 27, h[26] as usize);
        let mut data = pos + 27 + h[26] as u64;
        for &s in &segs {
            if packets == 1 {
                packet.extend(read_at(f, data, s as usize));
            }
            data += s as u64;
            if s < 255 {
                if packets == 1 {
                    if packet.get(1..7) == Some(b"vorbis") {
                        return Some(vorbis_comments(&packet[7..]));
                    }
                    if packet.get(0..8) == Some(b"OpusTags") {
                        return Some(vorbis_comments(&packet[8..]));
                    }
                    return Some(Map::new());
                }
                packets += 1;
            }
            if packet.len() > 2_000_000 {
                return Some(Map::new());
            }
        }
        pos = data;
    }
    Some(Map::new())
}

// ---- MP4 / M4A / M4V ----
fn mp4(f: &mut File, size: u64) -> Option<Map<String, Value>> {
    let first = read_at(f, 0, 8);
    if first.len() < 8 || &first[4..8] != b"ftyp" {
        return None;
    }
    // The boxes between a and b: (type, start of content, content length).
    fn boxes(f: &mut File, a: u64, b: u64) -> Vec<([u8; 4], u64, u64)> {
        let mut out = Vec::new();
        let mut pos = a;
        for _ in 0..4000 {
            if pos + 8 > b {
                break;
            }
            let h = read_at(f, pos, 16);
            if h.len() < 8 {
                break;
            }
            let (mut len, mut hl) = (be(&h[0..4]), 8u64);
            if len == 1 && h.len() >= 16 {
                len = be(&h[8..16]);
                hl = 16;
            } else if len == 0 {
                len = b - pos;
            }
            if len < hl {
                break;
            }
            out.push(([h[4], h[5], h[6], h[7]], pos + hl, len - hl));
            pos += len;
        }
        out
    }
    let find = |f: &mut File, a: u64, b: u64, want: &[u8; 4]| -> Option<(u64, u64)> {
        let mut pos = a;
        for _ in 0..4000 {
            if pos + 8 > b {
                return None;
            }
            let h = read_at(f, pos, 16);
            if h.len() < 8 {
                return None;
            }
            let (mut len, mut hl) = (be(&h[0..4]), 8u64);
            if len == 1 && h.len() >= 16 {
                len = be(&h[8..16]);
                hl = 16;
            } else if len == 0 {
                len = b - pos;
            }
            if len < hl {
                return None;
            }
            if &h[4..8] == want {
                return Some((pos + hl, len - hl));
            }
            pos += len;
        }
        None
    };
    let mut out = Map::new();
    let Some(moov) = find(f, 0, size, b"moov") else { return Some(out) };
    let Some(udta) = find(f, moov.0, moov.0 + moov.1, b"udta") else { return Some(out) };
    let Some(meta) = find(f, udta.0, udta.0 + udta.1, b"meta") else { return Some(out) };
    let Some(ilst) = find(f, meta.0 + 4, meta.0 + meta.1, b"ilst") else { return Some(out) };
    for (kind, s, l) in boxes(f, ilst.0, ilst.0 + ilst.1) {
        if l > 100_000 {
            continue;
        }
        let item = read_at(f, s, l as usize);
        if item.len() < 16 || &item[4..8] != b"data" {
            continue;
        }
        let end = (be(&item[0..4]) as usize).min(item.len()).max(16);
        let v = &item[16..end];
        let key = match &kind {
            b"\xa9nam" => Some("title"),
            b"\xa9ART" => Some("artist"),
            b"aART" => Some("albumartist"),
            b"\xa9alb" => Some("album"),
            b"\xa9day" => Some("year"),
            b"\xa9gen" => Some("genre"),
            b"tvsh" => Some("show"),
            _ => None,
        };
        if let Some(k) = key {
            out.insert(k.into(), json!(String::from_utf8_lossy(v).trim()));
        } else if (&kind == b"trkn" || &kind == b"disk") && v.len() >= 4 && be(&v[2..4]) != 0 {
            out.insert(if &kind == b"trkn" { "track" } else { "disc" }.into(), json!(be(&v[2..4]).to_string()));
        } else if &kind == b"tvsn" && v.len() >= 4 {
            out.insert("season".into(), json!(be(&v[0..4]).to_string()));
        } else if &kind == b"tves" && v.len() >= 4 {
            out.insert("episode".into(), json!(be(&v[0..4]).to_string()));
        }
    }
    Some(out)
}

// ---- Photos: the date taken ----
fn exif_date(buf: &[u8]) -> String {
    let mut i = 2;
    while i + 4 <= buf.len() {
        if buf[i] != 0xff {
            i += 1;
            continue;
        }
        let m = buf[i + 1];
        if m == 0xd9 || m == 0xda {
            break;
        }
        if m == 0xd8 || m == 0xff || (0xd0..=0xd7).contains(&m) || m == 0x01 {
            i += if m == 0xff { 1 } else { 2 };
            continue;
        }
        let len = be(&buf[i + 2..i + 4]) as usize;
        if m == 0xe1 && buf.get(i + 4..i + 8) == Some(b"Exif") {
            return tiff_date(buf, i + 10, buf.len().min(i + 2 + len));
        }
        i += 2 + len;
    }
    String::new()
}

fn tiff_date(buf: &[u8], t: usize, end: usize) -> String {
    let le = buf.get(t..t + 2) == Some(b"II");
    let u16_at = |o: usize| -> Option<usize> { buf.get(o..o + 2).map(|x| if le { u16::from_le_bytes([x[0], x[1]]) } else { u16::from_be_bytes([x[0], x[1]]) } as usize) };
    let u32_at = |o: usize| -> Option<usize> { buf.get(o..o + 4).map(|x| if le { u32::from_le_bytes([x[0], x[1], x[2], x[3]]) } else { u32::from_be_bytes([x[0], x[1], x[2], x[3]]) } as usize) };
    let entries = |ifd: usize| -> Vec<usize> {
        let Some(n) = u16_at(t + ifd) else { return Vec::new() };
        (0..n.min(300)).map(|k| t + ifd + 2 + k * 12).filter(|e| e + 12 <= end).collect()
    };
    let text = |e: usize| -> Option<String> {
        let at = t + u32_at(e + 8)?;
        buf.get(at..at + 19).map(latin1)
    };
    let Some(first) = u32_at(t + 4) else { return String::new() };
    let mut found = String::new();
    for e in entries(first) {
        match u16_at(e) {
            Some(0x8769) => {
                if let Some(sub) = u32_at(e + 8) {
                    for x in entries(sub) {
                        if u16_at(x) == Some(0x9003) {
                            return text(x).unwrap_or_default();
                        }
                    }
                }
            }
            Some(0x0132) => found = text(e).unwrap_or_default(),
            _ => {}
        }
    }
    found
}

/// dateParts: "2026:11:11 09:15:00" -> year, month, day and date.
fn date_parts_text(s: &str) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(c) = jsre::first(r"^(\d{4})[:-](\d{2})[:-](\d{2})", "", s) {
        let g = |i: usize| c.get(i).cloned().flatten().map(|x| x.1).unwrap_or_default();
        let (y, m, d) = (g(1), g(2), g(3));
        if !y.is_empty() && y != "0000" {
            out.insert("year".into(), json!(y));
            out.insert("month".into(), json!(m));
            out.insert("day".into(), json!(d));
            out.insert("date".into(), json!(format!("{y}-{m}-{d}")));
        }
    }
    out
}

/// dateParts for a file's change time (ms since 1970, `off` minutes from UTC on the computer's clock).
fn date_parts_ms(ms: i64, off: i64) -> Map<String, Value> {
    let day = crate::agent::run_tools::ymd(ms + off * 60_000);
    date_parts_text(&day)
}

// ---- What the name says ----
const JUNK: &str = r"\b(2160p|1080p|720p|480p|4k|uhd|hdr\d*|dv|web[- .]?dl|webrip|bluray|blu-ray|brrip|bdrip|dvdrip|hdtv|x26[45]|h\.?26[45]|hevc|avc|aac\d?(?:\.\d)?|ac3|dts|ddp?\d?(?:\.\d)?|atmos|10bit|remux|proper|repack|extended|internal|multi|subs?)\b[\s\S]*$";

fn words(s: &str) -> String {
    let t = jsre::replace(r"[._]+", "g", s, " ");
    let t = jsre::replace(r"\s+-\s*$", "", &t, "");
    let t = jsre::replace(r"\s+", "g", &t, " ");
    t.trim().to_string()
}

fn num_text(s: &str) -> String {
    s.parse::<u64>().map(|n| n.to_string()).unwrap_or_else(|_| s.to_string())
}

/// parseName: what a file name (no extension) says. kind: "video" looks for episode numbers and a film's year;
/// "audio" for "01 Artist - Title".
pub fn parse_name(name: &str, kind: &str) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("isEpisode".into(), json!(false));
    if kind != "video" && kind != "audio" {
        out.insert("title".into(), json!(words(name)));
        return out;
    }
    let cap = |src: &str, flags: &str| jsre::first(src, flags, name).map(|c| c.into_iter().map(|x| x.map(|y| y.1).unwrap_or_default()).collect::<Vec<String>>());
    if kind == "video" {
        let ep = cap(r"^(.*?)[\s._-]*\bs(\d{1,2})[\s._-]?e(\d{1,3})\b(.*)$", "i").or_else(|| cap(r"^(.*?)[\s._-]+(\d{1,2})x(\d{2,3})\b(.*)$", "i"));
        if let Some(ep) = ep {
            let rest = jsre::replace(r"^-\s*", "", &words(&jsre::replace(JUNK, "i", &ep[4], "")), "");
            out.insert("isEpisode".into(), json!(true));
            out.insert("show".into(), json!(words(&jsre::replace(r"[\s._-]*\(?(19|20)\d{2}\)?$", "", &ep[1], ""))));
            out.insert("season".into(), json!(num_text(&ep[2])));
            out.insert("episode".into(), json!(num_text(&ep[3])));
            out.insert("title".into(), json!(rest));
            return out;
        }
        if let Some(film) = cap(r"^(.*?)[\s._(\[-]+((?:19|20)\d{2})(?:[\s._)\]-]|$)", "") {
            if !film[1].trim().is_empty() {
                out.insert("title".into(), json!(words(&film[1])));
                out.insert("year".into(), json!(film[2]));
                return out;
            }
        }
        let t = words(&jsre::replace(JUNK, "i", name, ""));
        out.insert("title".into(), json!(if t.is_empty() { words(name) } else { t }));
        return out;
    }
    out.insert("title".into(), json!(words(name)));
    if let Some(song) = cap(r"^(?:(\d{1,3})[\s._-]+(?:-\s*)?)?(?:(.+?)\s+-\s+)?(.+)$", "") {
        if !song[1].is_empty() {
            out.insert("track".into(), json!(num_text(&song[1])));
        }
        if !song[2].is_empty() {
            out.insert("artist".into(), json!(words(&song[2])));
        }
        out.insert("title".into(), json!(words(&song[3])));
    }
    out
}

const AUDIO_X: &[&str] = &[".mp3", ".flac", ".m4a", ".aac", ".ogg", ".opus", ".oga", ".wav", ".wma", ".aiff", ".ape", ".wv", ".m4b"];
const VIDEO_X: &[&str] = &[".mp4", ".mkv", ".mov", ".avi", ".webm", ".wmv", ".m4v", ".mpg", ".mpeg", ".ts"];

/// mediaKind: "audio", "video" or "" for an extension like ".mp3".
pub fn media_kind(ext: &str) -> &'static str {
    if AUDIO_X.contains(&ext) {
        "audio"
    } else if VIDEO_X.contains(&ext) {
        "video"
    } else {
        ""
    }
}

/// js parseInt(s, 10) as text, or "" when it isn't a number ("3/12" -> "3").
fn int_text(s: &str) -> String {
    let t = s.trim_start();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    match digits.parse::<u64>() {
        Ok(0) | Err(_) => String::new(),
        Ok(n) => n.to_string(),
    }
}

/// mediaInfo: everything known about one file, tags first, then the name. `mtime`: the file's change time in ms,
/// `off`: the computer's offset from UTC in minutes (for the photo fallback date).
pub fn media_info(file: &Path, size: u64, mtime: i64, off: i64) -> Map<String, Value> {
    let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    let name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let from_name = parse_name(&name, media_kind(&ext));
    let mut tags: Map<String, Value> = Map::new();
    if let Ok(mut f) = File::open(file) {
        match ext.as_str() {
            ".mp3" | ".aac" | ".wav" | ".aiff" => {
                tags = id3v1(&mut f, size).unwrap_or_default();
                for (k, v) in id3v2(&mut f, size).unwrap_or_default() {
                    tags.insert(k, v);
                }
            }
            ".flac" => tags = flac(&mut f, size).unwrap_or_default(),
            ".ogg" | ".opus" | ".oga" => tags = ogg(&mut f, size).unwrap_or_default(),
            ".m4a" | ".mp4" | ".m4v" | ".mov" | ".m4b" => tags = mp4(&mut f, size).unwrap_or_default(),
            ".jpg" | ".jpeg" => {
                let d = date_parts_text(&exif_date(&read_at(&mut f, 0, 256 * 1024)));
                if d.contains_key("year") {
                    tags = d;
                    tags.insert("dated".into(), json!("taken"));
                }
            }
            _ => {}
        }
    }
    for v in tags.values_mut() {
        if let Some(s) = v.as_str() {
            *v = json!(jsre::replace(r"\s+", "g", s, " ").trim());
        }
    }
    let s = |t: &Map<String, Value>, k: &str| t.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if !s(&tags, "track").is_empty() {
        let t = int_text(&s(&tags, "track"));
        tags.insert("track".into(), json!(t));
    }
    if !s(&tags, "disc").is_empty() {
        let t = int_text(&s(&tags, "disc"));
        tags.insert("disc".into(), json!(t));
    }
    if !s(&tags, "year").is_empty() {
        let y = jsre::first(r"(1[89]|20)\d{2}", "", &s(&tags, "year")).and_then(|c| c.first().cloned().flatten()).map(|x| x.1).unwrap_or_default();
        tags.insert("year".into(), json!(y));
    }
    let mut info = from_name;
    for (k, v) in &tags {
        if v != "" && !v.is_null() {
            info.insert(k.clone(), v.clone());
        }
    }
    if !s(&tags, "season").is_empty() || !s(&tags, "episode").is_empty() {
        info.insert("isEpisode".into(), json!(true));
    }
    if s(&info, "year").is_empty() || s(&info, "month").is_empty() {
        for (k, v) in date_parts_ms(mtime, off) {
            if s(&info, &k).is_empty() {
                info.insert(k, v);
            }
        }
    }
    let tagged = ["title", "artist", "album", "show"].iter().any(|k| !s(&tags, k).is_empty());
    info.insert("tagged".into(), json!(tagged));
    info.insert("name".into(), json!(name));
    info.insert("ext".into(), json!(ext.trim_start_matches('.')));
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_episodes_films_and_songs() {
        let e = parse_name("star.trek.s01e04.the.naked.time.1080p.web-dl", "video");
        assert_eq!(e["isEpisode"], true);
        assert_eq!(e["show"], "star trek");
        assert_eq!(e["season"], "1");
        assert_eq!(e["episode"], "4");
        assert_eq!(e["title"], "the naked time");
        let f = parse_name("The.Lighthouse.2019.1080p.BluRay", "video");
        assert_eq!(f["title"], "The Lighthouse");
        assert_eq!(f["year"], "2019");
        let s = parse_name("03 Queen - Bohemian Rhapsody", "audio");
        assert_eq!(s["track"], "3");
        assert_eq!(s["artist"], "Queen");
        assert_eq!(s["title"], "Bohemian Rhapsody");
    }

    #[test]
    fn an_id3_tag_is_read() {
        let dir = std::env::temp_dir().join(format!("ls-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x.mp3");
        let frame = |id: &str, text: &str| {
            let mut b = id.as_bytes().to_vec();
            b.extend(((text.len() + 1) as u32).to_be_bytes());
            b.extend([0, 0, 3]);
            b.extend(text.as_bytes());
            b
        };
        let mut body = frame("TIT2", "Song");
        body.extend(frame("TPE1", "Band"));
        body.extend(frame("TRCK", "3/12"));
        let n = body.len() as u32;
        let mut head = b"ID3\x03\x00\x00".to_vec();
        head.extend([(n >> 21 & 0x7f) as u8, (n >> 14 & 0x7f) as u8, (n >> 7 & 0x7f) as u8, (n & 0x7f) as u8]);
        head.extend(body);
        head.extend([0u8; 64]);
        std::fs::write(&file, &head).unwrap();
        let info = media_info(&file, head.len() as u64, 0, 0);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(info["title"], "Song");
        assert_eq!(info["artist"], "Band");
        assert_eq!(info["track"], "3");
        assert_eq!(info["tagged"], true);
    }
}
