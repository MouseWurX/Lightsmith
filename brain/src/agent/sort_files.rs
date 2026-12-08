// Sort and rename (hands.js sort_files, sort-library.js planSort, media-tags.js): a folder of music, videos or photos
// put into the person's naming rules (Settings, Hands), from what each file says about itself (song tags, episode
// numbers, the date a photo was taken) or else its name and folders. It only plans: the rows go on the Files card,
// and hands_files::apply_files moves the ticked ones, never overwriting, with a journal entry so Undo takes it all
// back (folders the moves left empty are removed, and come back first on Undo).
//
// The tags are read straight from the files as Node reads them (ID3v2 and ID3v1, FLAC, Ogg Vorbis and Opus, MP4, a
// JPEG's EXIF date), never the whole file. A file's date is the computer's clock in UTC (the chat refuses any other
// zone before a tool runs). Names are ordered as Node's localeCompare with numeric on orders them, for the names this
// port can order with certainty; any other name is refused by name.

use super::hands_files::{self, Plan, Row};
use super::{jsre, unsupported, Built, Env};
use crate::hands;
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const MAX_SORT_ROWS: usize = 1000;
const MAX_SEEN: usize = 50_000;
const MAX_PATH: usize = 250;
const SIDECARS: &[&str] = &[".srt", ".sub", ".idx", ".ass", ".ssa", ".vtt", ".lrc", ".nfo"];
const AUDIO_X: &[&str] = &[".mp3", ".flac", ".m4a", ".aac", ".ogg", ".opus", ".oga", ".wav", ".wma", ".aiff", ".ape", ".wv", ".m4b"];
const VIDEO_X: &[&str] = &[".mp4", ".mkv", ".mov", ".avi", ".webm", ".wmv", ".m4v", ".mpg", ".mpeg", ".ts"];

/// path.extname, as Node's posix rules give it.
fn extname(p: &str) -> String {
    let base = p.rsplit(['/', '\\']).next().unwrap_or("");
    let lead = base.len() - base.trim_start_matches('.').len();
    match base[lead..].rfind('.') {
        Some(i) => base[lead + i..].to_string(),
        None => String::new(),
    }
}

fn base_of(p: &str) -> String {
    p.rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

/// path.basename(p, ext): the name less the ending when it ends so and is more than it.
fn base_less(p: &str, ext: &str) -> String {
    let b = base_of(p);
    if !ext.is_empty() && b.len() > ext.len() && b.ends_with(ext) {
        b[..b.len() - ext.len()].to_string()
    } else {
        b
    }
}

fn dir_of(p: &str) -> String {
    js::ps(Path::new(p).parent().unwrap_or(Path::new("")))
}

pub fn media_kind(ext: &str) -> &'static str {
    if AUDIO_X.contains(&ext) {
        "audio"
    } else if VIDEO_X.contains(&ext) {
        "video"
    } else {
        ""
    }
}

// ---- the tags (media-tags.js) -----------------------------------------------------------------------------------

struct File {
    f: std::fs::File,
}

impl File {
    /// readAt: up to len bytes from pos (fewer at the end).
    fn at(&mut self, pos: u64, len: usize) -> Vec<u8> {
        let mut b = vec![0u8; len];
        if len == 0 || self.f.seek(SeekFrom::Start(pos)).is_err() {
            return Vec::new();
        }
        let mut n = 0;
        while n < len {
            match self.f.read(&mut b[n..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => n += k,
            }
        }
        b.truncate(n);
        b
    }
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

fn latin1_at(b: &[u8], a: usize, z: usize) -> String {
    let z = z.min(b.len());
    if a >= z {
        return String::new();
    }
    latin1(&b[a..z])
}

/// Buffer's utf8 toString (bad bytes as U+FFFD).
fn utf8(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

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
        utf8(b)
    } else {
        latin1(b)
    };
    s.split('\0').find(|x| !x.is_empty()).map(|x| js::trim(x).to_string()).unwrap_or_default()
}

fn syncsafe(b: &[u8], o: usize) -> u64 {
    (((b[o] & 0x7f) as u64) << 21) | (((b[o + 1] & 0x7f) as u64) << 14) | (((b[o + 2] & 0x7f) as u64) << 7) | (b[o + 3] & 0x7f) as u64
}

fn be(b: &[u8], o: usize, n: usize) -> u64 {
    b[o..o + n].iter().fold(0u64, |a, &x| (a << 8) | x as u64)
}

fn le32(b: &[u8], o: usize) -> Option<u64> {
    b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as u64)
}

type Tags = Vec<(String, String)>;

fn set(t: &mut Tags, k: &str, v: String) {
    match t.iter_mut().find(|(x, _)| x == k) {
        Some(e) => e.1 = v,
        None => t.push((k.to_string(), v)),
    }
}

fn has(t: &Tags, k: &str) -> bool {
    t.iter().any(|(x, v)| x == k && !v.is_empty())
}

fn id3v2(fd: &mut File, size: u64) -> Option<Tags> {
    let head = fd.at(0, 10);
    if head.len() < 10 || latin1_at(&head, 0, 3) != "ID3" {
        return None;
    }
    let (ver, flags, total) = (head[3], head[5], syncsafe(&head, 6));
    let mut out = Tags::new();
    let mut pos = 10u64;
    let end = (10 + total).min(size);
    let tag: Option<Vec<u8>> = if flags & 0x80 != 0 && ver < 4 {
        let raw = fd.at(10, total.min(16_000_000) as usize);
        let mut bytes = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            bytes.push(raw[i]);
            if raw[i] == 0xff && raw.get(i + 1) == Some(&0) {
                i += 1;
            }
            i += 1;
        }
        Some(bytes)
    } else {
        None
    };
    let get = |fd: &mut File, p: u64, n: usize| -> Vec<u8> {
        match &tag {
            Some(t) => {
                let a = (p as usize).saturating_sub(10).min(t.len());
                t[a..(a + n).min(t.len())].to_vec()
            }
            None => fd.at(p, n),
        }
    };
    if flags & 0x40 != 0 {
        let x = get(fd, pos, 4);
        if x.len() < 4 {
            return Some(out);
        }
        pos += if ver == 4 { syncsafe(&x, 0) } else { be(&x, 0, 4) + 4 };
    }
    let hl: u64 = if ver == 2 { 6 } else { 10 };
    let mut k = 0;
    while k < 400 && pos + hl <= end {
        k += 1;
        let fh = get(fd, pos, hl as usize);
        if (fh.len() as u64) < hl || fh[0] == 0 {
            break;
        }
        let id = latin1_at(&fh, 0, if ver == 2 { 3 } else { 4 });
        let len = if ver == 2 { be(&fh, 3, 3) } else if ver == 4 { syncsafe(&fh, 4) } else { be(&fh, 4, 4) };
        if !jsre::test(r"^[A-Z0-9]{3,4}$", "", &id) || len == 0 || pos + hl + len > end {
            break;
        }
        if let Some(key) = id3_key(&id) {
            if len < 4096 && !has(&out, key) {
                let v = id3_text(&get(fd, pos + hl, len as usize));
                if !v.is_empty() {
                    set(&mut out, key, v);
                }
            }
        }
        pos += hl + len;
    }
    Some(out)
}

fn id3v1(fd: &mut File, size: u64) -> Option<Tags> {
    if size < 128 {
        return None;
    }
    let b = fd.at(size - 128, 128);
    if b.len() < 128 || latin1_at(&b, 0, 3) != "TAG" {
        return None;
    }
    let t = |a: usize, z: usize| {
        let s = latin1_at(&b, a, z);
        let s = match s.find('\0') {
            Some(i) => s[..i].to_string(),
            None => s,
        };
        js::trim(&s).to_string()
    };
    let mut out = vec![("title".to_string(), t(3, 33)), ("artist".to_string(), t(33, 63)), ("album".to_string(), t(63, 93)), ("year".to_string(), t(93, 97))];
    if b[125] == 0 && b[126] != 0 {
        out.push(("track".into(), b[126].to_string()));
    }
    Some(out)
}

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

fn vorbis_comments(b: &[u8]) -> Tags {
    let mut out = Tags::new();
    // A read past the end throws in Node, and the catch keeps what was read.
    let Some(v) = le32(b, 0) else { return out };
    let mut o = 4 + v as usize;
    let Some(n) = le32(b, o) else { return out };
    o += 4;
    let mut i = 0;
    while (i as u64) < n && i < 500 && o + 4 <= b.len() {
        i += 1;
        let len = le32(b, o).unwrap_or(0) as usize;
        o += 4;
        let s = utf8(&b[o.min(b.len())..b.len().min(o.saturating_add(len))]);
        o = o.saturating_add(len);
        let eq = s.find('=');
        // slice(0, -1) when there is no "=": all but the last UTF-16 unit.
        let key_raw = match eq {
            Some(e) => s[..e].to_string(),
            None => {
                let u: Vec<u16> = s.encode_utf16().collect();
                String::from_utf16_lossy(&u[..u.len().saturating_sub(1)])
            }
        };
        if let Some(key) = vorbis_key(&key_raw.to_uppercase()) {
            if !has(&out, key) {
                let val = match eq {
                    Some(e) => s[e + 1..].to_string(),
                    None => s.clone(),
                };
                set(&mut out, key, js::trim(&val).to_string());
            }
        }
    }
    out
}

fn flac(fd: &mut File, size: u64) -> Option<Tags> {
    if latin1(&fd.at(0, 4)) != "fLaC" {
        return None;
    }
    let mut pos = 4u64;
    let mut k = 0;
    while k < 64 && pos + 4 <= size {
        k += 1;
        let h = fd.at(pos, 4);
        if h.len() < 4 {
            break;
        }
        let (last, kind, len) = (h[0] & 0x80, h[0] & 0x7f, be(&h, 1, 3));
        if kind == 4 {
            return Some(vorbis_comments(&fd.at(pos + 4, len.min(1_000_000) as usize)));
        }
        if last != 0 {
            break;
        }
        pos += 4 + len;
    }
    Some(Tags::new())
}

fn ogg(fd: &mut File, size: u64) -> Option<Tags> {
    if latin1(&fd.at(0, 4)) != "OggS" {
        return None;
    }
    let (mut pos, mut packet, mut packets) = (0u64, Vec::<u8>::new(), 0);
    let mut k = 0;
    while k < 200 && pos + 27 <= size {
        k += 1;
        let h = fd.at(pos, 27);
        if h.len() < 27 || latin1_at(&h, 0, 4) != "OggS" {
            break;
        }
        let segs = fd.at(pos + 27, h[26] as usize);
        let mut data = pos + 27 + h[26] as u64;
        for s in segs {
            if packets == 1 {
                packet.extend(fd.at(data, s as usize));
            }
            data += s as u64;
            if s < 255 {
                if packets == 1 {
                    if latin1_at(&packet, 1, 7) == "vorbis" {
                        return Some(vorbis_comments(&packet[7.min(packet.len())..]));
                    }
                    if latin1_at(&packet, 0, 8) == "OpusTags" {
                        return Some(vorbis_comments(&packet[8.min(packet.len())..]));
                    }
                    return Some(Tags::new());
                }
                packets += 1;
            }
            if packet.len() > 2_000_000 {
                return Some(Tags::new());
            }
        }
        pos = data;
    }
    Some(Tags::new())
}

fn mp4(fd: &mut File, size: u64) -> Built<Option<Tags>> {
    let first = fd.at(0, 8);
    if first.len() < 8 || latin1_at(&first, 4, 8) != "ftyp" {
        return Ok(None);
    }
    // Walks boxes between a and b; fn(type, start of content, content length) false stops.
    type Visit<'a> = dyn FnMut(&mut File, &[u8], u64, u64) -> bool + 'a;
    fn walk(fd: &mut File, a: u64, b: u64, f: &mut Visit) {
        let mut pos = a;
        let mut k = 0;
        while k < 4000 && pos + 8 <= b {
            k += 1;
            let h = fd.at(pos, 16);
            if h.len() < 8 {
                return;
            }
            let (mut len, mut hl) = (be(&h, 0, 4), 8u64);
            if len == 1 && h.len() >= 16 {
                len = be(&h, 8, 8);
                hl = 16;
            } else if len == 0 {
                len = b - pos;
            }
            if len < hl {
                return;
            }
            let kind = h[4..8].to_vec();
            if !f(fd, &kind, pos + hl, len - hl) {
                return;
            }
            pos += len;
        }
    }
    let boxed = |fd: &mut File, a: u64, b: u64, want: &[u8]| -> Option<(u64, u64)> {
        let mut r = None;
        walk(fd, a, b, &mut |_, t, s, l| {
            if t == want {
                r = Some((s, l));
                return false;
            }
            true
        });
        r
    };
    let Some(moov) = boxed(fd, 0, size, b"moov") else { return Ok(Some(Tags::new())) };
    let Some(udta) = boxed(fd, moov.0, moov.0 + moov.1, b"udta") else { return Ok(Some(Tags::new())) };
    let Some(meta) = boxed(fd, udta.0, udta.0 + udta.1, b"meta") else { return Ok(Some(Tags::new())) };
    let Some(ilst) = boxed(fd, meta.0 + 4, meta.0 + meta.1, b"ilst") else { return Ok(Some(Tags::new())) };
    let mut out = Tags::new();
    walk(fd, ilst.0, ilst.0 + ilst.1, &mut |fd, kind, s, l| {
        if l > 100_000 {
            return true;
        }
        let item = fd.at(s, l as usize);
        if item.len() < 16 || latin1_at(&item, 4, 8) != "data" {
            return true;
        }
        let end = be(&item, 0, 4) as usize;
        // subarray(16, end) with an end below 16 is empty.
        let v = if end >= 16 { &item[16..end.min(item.len())] } else { &item[0..0] };
        let key = match kind {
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
            set(&mut out, k, js::trim(&utf8(v)).to_string());
        } else if (kind == b"trkn" || kind == b"disk") && v.len() >= 4 && be(v, 2, 2) != 0 {
            set(&mut out, if kind == b"trkn" { "track" } else { "disc" }, be(v, 2, 2).to_string());
        } else if kind == b"tvsn" && v.len() >= 4 {
            set(&mut out, "season", be(v, 0, 4).to_string());
        } else if kind == b"tves" && v.len() >= 4 {
            set(&mut out, "episode", be(v, 0, 4).to_string());
        }
        true
    });
    Ok(Some(out))
}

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
            i += 2 - usize::from(m == 0xff);
            continue;
        }
        let len = be(buf, i + 2, 2) as usize;
        if m == 0xe1 && latin1_at(buf, i + 4, i + 8) == "Exif" {
            return tiff_date(buf, i + 10, buf.len().min(i + 2 + len));
        }
        i += 2 + len;
    }
    String::new()
}

fn tiff_date(buf: &[u8], t: usize, end: usize) -> String {
    let le = latin1_at(buf, t, t + 2) == "II";
    let u16_ = |o: usize| -> Option<u64> { buf.get(o..o + 2).map(|x| if le { u16::from_le_bytes([x[0], x[1]]) as u64 } else { u16::from_be_bytes([x[0], x[1]]) as u64 }) };
    let u32_ = |o: usize| -> Option<u64> { buf.get(o..o + 4).map(|x| if le { u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as u64 } else { u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as u64 }) };
    let entries = |ifd: u64| -> Option<Vec<usize>> {
        let n = u16_(t + ifd as usize)?;
        Some((0..n.min(300) as usize).map(|k| t + ifd as usize + 2 + k * 12).filter(|e| e + 12 <= end).collect())
    };
    let s = |e: usize| -> Option<String> {
        let o = t + u32_(e + 8)? as usize;
        Some(latin1_at(buf, o, o + 19))
    };
    let go = || -> Option<String> {
        let mut found = String::new();
        for e in entries(u32_(t + 4)?)? {
            if u16_(e)? == 0x8769 {
                for x in entries(u32_(e + 8)?)? {
                    if u16_(x)? == 0x9003 {
                        return s(x);
                    }
                }
            }
            if u16_(e)? == 0x0132 {
                found = s(e)?;
            }
        }
        Some(found)
    };
    go().unwrap_or_default()
}

/// dateParts: "2026:11:11 09:15:00" or a time (ms, UTC) into year, month, day and date.
fn date_parts_text(d: &str) -> Vec<(String, String)> {
    let Some(m) = jsre::first(r"^(\d{4})[:-](\d{2})[:-](\d{2})", "", d) else { return Vec::new() };
    let g = |i: usize| m[i].clone().map(|x| x.1).unwrap_or_default();
    parts(g(1), g(2), g(3))
}

fn date_parts_ms(ms: i64) -> Vec<(String, String)> {
    let day = super::run_tools::ymd(ms);
    parts(day[0..4].to_string(), day[5..7].to_string(), day[8..10].to_string())
}

fn parts(y: String, m: String, d: String) -> Vec<(String, String)> {
    if y.is_empty() || y == "0000" {
        return Vec::new();
    }
    vec![("year".into(), y.clone()), ("month".into(), m.clone()), ("day".into(), d.clone()), ("date".into(), format!("{y}-{m}-{d}"))]
}

const JUNK: &str = r"\b(2160p|1080p|720p|480p|4k|uhd|hdr\d*|dv|web[- .]?dl|webrip|bluray|blu-ray|brrip|bdrip|dvdrip|hdtv|x26[45]|h\.?26[45]|hevc|avc|aac\d?(?:\.\d)?|ac3|dts|ddp?\d?(?:\.\d)?|atmos|10bit|remux|proper|repack|extended|internal|multi|subs?)\b.*$";

fn words(s: &str) -> String {
    let t = jsre::replace(r"[._]+", "g", s, " ");
    let t = jsre::replace(r"\s+-\s*$", "", &t, "");
    let t = jsre::replace(r"\s+", "g", &t, " ");
    js::trim(&t).to_string()
}

fn number_text(s: &str) -> String {
    js::num_text(js::str_number(s))
}

/// parseName: what a file's name says.
pub fn parse_name(n: &str, kind: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let g = |m: &Vec<Option<(usize, String)>>, i: usize| m.get(i).cloned().flatten().map(|x| x.1).unwrap_or_default();
    if kind != "video" && kind != "audio" {
        out.insert("isEpisode".into(), json!(false));
        out.insert("title".into(), json!(words(n)));
        return out;
    }
    let ep = if kind == "video" { jsre::first(r"^(.*?)[\s._-]*\bs(\d{1,2})[\s._-]?e(\d{1,3})\b(.*)$", "i", n).or_else(|| jsre::first(r"^(.*?)[\s._-]+(\d{1,2})x(\d{2,3})\b(.*)$", "i", n)) } else { None };
    if let Some(ep) = ep {
        let rest = jsre::replace(r"^-\s*", "", &words(&jsre::replace(JUNK, "i", &g(&ep, 4), "")), "");
        out.insert("isEpisode".into(), json!(true));
        out.insert("show".into(), json!(words(&jsre::replace(r"[\s._-]*\(?(19|20)\d{2}\)?$", "", &g(&ep, 1), ""))));
        out.insert("season".into(), json!(number_text(&g(&ep, 2))));
        out.insert("episode".into(), json!(number_text(&g(&ep, 3))));
        out.insert("title".into(), json!(rest));
        return out;
    }
    if kind == "video" {
        if let Some(film) = jsre::first(r"^(.*?)[\s._(\[-]+((?:19|20)\d{2})(?:[\s._)\]-]|$)", "", n) {
            if !js::trim(&g(&film, 1)).is_empty() {
                out.insert("isEpisode".into(), json!(false));
                out.insert("title".into(), json!(words(&g(&film, 1))));
                out.insert("year".into(), json!(g(&film, 2)));
                return out;
            }
        }
        let t = words(&jsre::replace(JUNK, "i", n, ""));
        out.insert("isEpisode".into(), json!(false));
        out.insert("title".into(), json!(if t.is_empty() { words(n) } else { t }));
        return out;
    }
    out.insert("isEpisode".into(), json!(false));
    out.insert("title".into(), json!(words(n)));
    if let Some(song) = jsre::first(r"^(?:(\d{1,3})[\s._-]+(?:-\s*)?)?(?:(.+?)\s+-\s+)?(.+)$", "", n) {
        if !g(&song, 1).is_empty() {
            out.insert("track".into(), json!(number_text(&g(&song, 1))));
        }
        if !g(&song, 2).is_empty() {
            out.insert("artist".into(), json!(words(&g(&song, 2))));
        }
        out.insert("title".into(), json!(words(&g(&song, 3))));
    }
    out
}

/// parseInt(s, 10) as text, or "" for NaN and 0.
fn int_text(s: &str) -> String {
    let t = js::trim(s);
    let (sign, digits) = match t.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", t.strip_prefix('+').unwrap_or(t)),
    };
    let d: String = digits.chars().take_while(char::is_ascii_digit).collect();
    if d.is_empty() {
        return String::new();
    }
    let n = js::str_number(&d);
    if n == 0.0 {
        return String::new();
    }
    format!("{sign}{}", js::num_text(n))
}

/// mediaInfo: everything known about one file, tags first, then its name. `mtime` is the file's time (ms).
pub fn media_info(file: &Path, size: u64, mtime: i64) -> Built<Map<String, Value>> {
    let fs_ = js::ps(file);
    let ext_raw = extname(&fs_);
    let ext = ext_raw.to_lowercase();
    let name = base_less(&fs_, &ext_raw);
    let from_name = parse_name(&name, media_kind(&ext));
    let mut tags = Tags::new();
    if let Ok(f) = std::fs::File::open(file) {
        let mut fd = File { f };
        if [".mp3", ".aac", ".wav", ".aiff"].contains(&ext.as_str()) {
            tags = id3v1(&mut fd, size).unwrap_or_default();
            for (k, v) in id3v2(&mut fd, size).unwrap_or_default() {
                set(&mut tags, &k, v);
            }
        } else if ext == ".flac" {
            tags = flac(&mut fd, size).unwrap_or_default();
        } else if [".ogg", ".opus", ".oga"].contains(&ext.as_str()) {
            tags = ogg(&mut fd, size).unwrap_or_default();
        } else if [".m4a", ".mp4", ".m4v", ".mov", ".m4b"].contains(&ext.as_str()) {
            tags = mp4(&mut fd, size)?.unwrap_or_default();
        } else if ext == ".jpg" || ext == ".jpeg" {
            let d = date_parts_text(&exif_date(&fd.at(0, 256 * 1024)));
            if !d.is_empty() {
                tags = d;
                tags.push(("dated".into(), "taken".into()));
            }
        }
    }
    for t in tags.iter_mut() {
        t.1 = js::trim(&jsre::replace(r"\s+", "g", &t.1, " ")).to_string();
    }
    let get = |t: &Tags, k: &str| t.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
    if let Some(v) = get(&tags, "track").filter(|v| !v.is_empty()) {
        set(&mut tags, "track", int_text(&v));
    }
    if let Some(v) = get(&tags, "disc").filter(|v| !v.is_empty()) {
        set(&mut tags, "disc", int_text(&v));
    }
    if let Some(v) = get(&tags, "year").filter(|v| !v.is_empty()) {
        let y = jsre::first(r"(1[89]|20)\d{2}", "", &v).and_then(|m| m[0].clone()).map(|x| x.1).unwrap_or_default();
        set(&mut tags, "year", y);
    }
    let mut info = from_name;
    for (k, v) in &tags {
        if !v.is_empty() {
            info.insert(k.clone(), json!(v));
        }
    }
    if has(&tags, "season") || has(&tags, "episode") {
        info.insert("isEpisode".into(), json!(true));
    }
    let empty = |m: &Map<String, Value>, k: &str| m.get(k).is_none_or(|v| !js::truthy(Some(v)));
    if empty(&info, "year") || empty(&info, "month") {
        for (k, v) in date_parts_ms(mtime) {
            if empty(&info, &k) {
                info.insert(k, json!(v));
            }
        }
    }
    let tagged = has(&tags, "title") || has(&tags, "artist") || has(&tags, "album") || has(&tags, "show");
    info.insert("tagged".into(), json!(tagged));
    info.insert("name".into(), json!(name));
    info.insert("ext".into(), json!(if ext.is_empty() { String::new() } else { ext[1..].to_string() }));
    Ok(info)
}

// ---- planning (sort-library.js) ---------------------------------------------------------------------------------

/// localeCompare with numeric on (ICU's root order) for the names this port orders with certainty: spaces, then
/// `_`, `-`, `,`, `;`, `!`, `'`, `(`, `)`, `[`, `]`, `&`, `.`, then numbers by their value, then letters with case
/// second; leading zeros count for nothing. None for any other character. Two names in one folder that come out the
/// same ("1" and "01") are refused where they are ordered, as ICU's tie-break there isn't ported.
fn numeric_key(name: &str) -> Option<(Vec<u64>, Vec<u8>)> {
    let mut primary = Vec::new();
    let mut tertiary = Vec::new();
    let cs: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let ch = cs[i];
        if ch.is_ascii_digit() {
            let start = i;
            while i < cs.len() && cs[i].is_ascii_digit() {
                i += 1;
            }
            let run: String = cs[start..i].iter().collect();
            let run = run.trim_start_matches('0');
            if run.len() > 18 {
                return None;
            }
            primary.push(100);
            primary.push(if run.is_empty() { 0 } else { run.parse::<u64>().ok()? });
            tertiary.push(0);
            continue;
        }
        let (p, t) = match ch {
            ' ' => (1, 0),
            '_' => (2, 0),
            '-' => (3, 0),
            ',' => (4, 0),
            ';' => (5, 0),
            '!' => (6, 0),
            '\'' => (7, 0),
            '(' => (8, 0),
            ')' => (9, 0),
            '[' => (10, 0),
            ']' => (11, 0),
            '&' => (12, 0),
            '.' => (13, 0),
            'a'..='z' => (200 + ch as u64 - 'a' as u64, 0),
            'A'..='Z' => (200 + ch as u64 - 'A' as u64, 1),
            _ => return None,
        };
        primary.push(p);
        tertiary.push(t);
        i += 1;
    }
    Some((primary, tertiary))
}

/// walk: every file under dir (and its subfolders when deep), names in order so a {n} count is the same each time.
fn walk(env: &Env, m: &crate::Machine, dir: &Path, deep: bool, skip: &[String]) -> Built<(Vec<String>, bool)> {
    let c = hands::Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() };
    let mut files = Vec::new();
    let mut seen = 0usize;
    fn go(c: &hands::Cx, d: &Path, deep: bool, skip: &[String], seen: &mut usize, files: &mut Vec<String>) -> Built<()> {
        let Ok(rd) = std::fs::read_dir(d) else { return Ok(()) };
        let mut list = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(k) = numeric_key(&name) else { return unsupported("sort_files ordering names with characters other than letters, digits, spaces and plain marks, or numbers with leading zeros (JS localeCompare)") };
            list.push((k, name, e));
        }
        list.sort_by(|a, b| a.0.cmp(&b.0));
        if list.windows(2).any(|w| w[0].0 == w[1].0) {
            return unsupported("sort_files on a folder with two names that differ only in leading zeros (ICU's tie-break)");
        }
        for (_, name, e) in list {
            *seen += 1;
            if *seen > MAX_SEEN {
                return Ok(());
            }
            let p = d.join(&name);
            let ps = js::ps(&p);
            let ft = e.file_type().ok();
            if name.starts_with('.') || ft.is_some_and(|t| t.is_symlink()) || hands::is_sensitive(c, &ps) || skip.iter().any(|s| js::resolve(Path::new(s)) == js::resolve(&p)) {
                continue;
            }
            if ft.is_some_and(|t| t.is_dir()) {
                if deep {
                    go(c, &p, deep, skip, seen, files)?;
                }
            } else if ft.is_some_and(|t| t.is_file()) {
                files.push(ps);
            }
        }
        Ok(())
    }
    go(&c, dir, deep, skip, &mut seen, &mut files)?;
    Ok((files, seen > MAX_SEEN))
}

/// planSort: the rows a sort would make. Err is the plain reason Node throws.
pub fn plan_sort(env: &Env, m: &crate::Machine, args: &Value, now: i64) -> Built<Result<Plan, String>> {
    macro_rules! tryr {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            }
        };
    }
    let pick = args.get("folder").filter(|v| js::truthy(Some(v))).cloned().or_else(|| js::concat_list(args.get("paths").filter(|v| js::truthy(Some(v)))).into_iter().next());
    let dir = tryr!(hands_files::guard(env, m, pick.as_ref(), true, "That folder"));
    let dir_s = js::ps(&dir);
    if !dir.is_dir() {
        return Ok(Err(format!("{dir_s} is not a folder.")));
    }
    let want: Vec<String> = js::concat_list(args.get("kinds").filter(|v| js::truthy(Some(v)))).iter().map(|k| js::string(Some(k)).to_lowercase()).filter(|k| !k.is_empty()).collect();
    let all = hands::settings(&env.cfg)["sortRules"].as_array().cloned().unwrap_or_default();
    let mut rules: Vec<Value> = all.into_iter().filter(|r| js::truthy(r.get("on")) && js::truthy(r.get("pattern"))).collect();
    let s = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if !want.is_empty() {
        rules.retain(|r| want.contains(&s(r, "id")) || want.contains(&s(r, "label").to_lowercase()));
    }
    if rules.is_empty() {
        return Ok(Err(if want.is_empty() { "No naming rules are switched on. Set them in Settings, Hands, under Sort and rename.".into() } else { format!("No naming rule called {} is switched on. They are in Settings, Hands, under Sort and rename.", want.join(", ")) }));
    }
    let mut dest_why: Vec<(String, String)> = Vec::new();
    for r in &rules {
        let dest = s(r, "dest");
        if !dest.is_empty() {
            if let Err(e) = hands_files::guard(env, m, Some(&json!(dest)), false, &dest) {
                dest_why.push((s(r, "id"), format!("The {} folder ({dest}) isn't one I may use: {e}", s(r, "label"))));
            }
        }
    }
    let exts: HashSet<String> = rules.iter().flat_map(|r| r["exts"].as_array().cloned().unwrap_or_default()).filter_map(|e| e.as_str().map(str::to_string)).collect();
    let skip: Vec<String> = rules.iter().map(|r| s(r, "dest")).filter(|d| !d.is_empty() && *d != dir_s).collect();
    let (files, cut) = walk(env, m, &dir, args.get("subfolders") != Some(&Value::Bool(false)), &skip)?;
    let mut by_dir: Vec<(String, Vec<String>)> = Vec::new();
    for f in &files {
        let d = dir_of(f);
        match by_dir.iter_mut().find(|(x, _)| *x == d) {
            Some(e) => e.1.push(base_of(f)),
            None => by_dir.push((d, vec![base_of(f)])),
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let (mut more, mut fine) = (0usize, 0usize);
    let row = |rows: &mut Vec<Row>, op: &str, from: &str, to: &str, note: &str, blocked: &str| rows.push(Row { id: (rows.len() + 1).to_string(), op: op.into(), from: from.into(), to: to.into(), note: note.into(), blocked: blocked.into(), ..Default::default() });
    let clash = |taken: &mut HashSet<String>, to: &str, from: &str| -> String {
        let key = to.to_lowercase();
        if taken.contains(&key) {
            return "Two files would get the same name.".into();
        }
        if Path::new(to).exists() && to.to_lowercase() != from.to_lowercase() {
            return "Something with that name is already there (nothing is overwritten).".into();
        }
        if js::len16(to) > MAX_PATH {
            return "That name would be too long for Windows.".into();
        }
        taken.insert(key);
        String::new()
    };
    let recent = now - 2 * 60_000;
    for file in &files {
        let ext = extname(file);
        if !exts.contains(&ext.to_lowercase()) || jsre::test(r"\.(crdownload|part|partial|download|tmp|opdownload|!qb|aria2)$", "i", file) {
            continue;
        }
        let Ok(st) = std::fs::metadata(file) else { continue };
        let mtime = st.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        if mtime > recent {
            continue;
        }
        let mut info = media_info(Path::new(file), st.len(), mtime)?;
        let episode = info.get("isEpisode") == Some(&Value::Bool(true));
        let e = ext.to_lowercase();
        let Some(rule) = rules.iter().find(|r| {
            let when = s(r, "when");
            js::truthy(r.get("on")) && js::truthy(r.get("pattern")) && r["exts"].as_array().is_some_and(|x| x.iter().any(|y| y == e.as_str())) && (when != "episode" || episode) && (when != "notEpisode" || !episode)
        }) else {
            continue;
        };
        let tagged = info.get("tagged") == Some(&Value::Bool(true));
        let mut guessed = false;
        if media_kind(&e) == "audio" && !tagged {
            // folderGuess: the album and artist from the folders a song sits in, inside the folder being sorted.
            let rel_dir = Path::new(file).parent().map(Path::to_path_buf).unwrap_or_default();
            let rel: Vec<String> = rel_dir.strip_prefix(&dir).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            let mut g: Vec<(&str, String)> = Vec::new();
            if !rel.is_empty() {
                g.push(("album", rel[rel.len() - 1].clone()));
            }
            if rel.len() >= 2 {
                g.push(("artist", rel[rel.len() - 2].clone()));
            }
            for (k, v) in g {
                if !js::truthy(info.get(k)) {
                    info.insert(k.into(), json!(v));
                    guessed = true;
                }
            }
        }
        let id = s(rule, "id");
        let n = match counts.iter_mut().find(|(k, _)| *k == id) {
            Some(c) => {
                c.1 += 1;
                c.1
            }
            None => {
                counts.push((id.clone(), 1));
                1
            }
        };
        info.insert("n".into(), json!(n.to_string()));
        info.insert("folder".into(), json!(base_of(&dir_of(file))));
        let Some(parts) = hands::fill_pattern(&s(rule, "pattern"), &info) else { continue };
        let dest = s(rule, "dest");
        let base_dir = if dest.is_empty() { dir.clone() } else { PathBuf::from(&dest) };
        let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
        let to = format!("{}{ext}", js::ps(&js::join(&base_dir, &refs)));
        if to == *file {
            fine += 1;
            continue;
        }
        if rows.len() >= MAX_SORT_ROWS {
            more += 1;
            continue;
        }
        let note = format!("{}{}", s(rule, "label"), if tagged { "" } else if guessed { ", from its name and folders" } else { ", from its name" });
        let main_why = match dest_why.iter().find(|(k, _)| *k == id) {
            Some((_, w)) => w.clone(),
            None => clash(&mut taken, &to, file),
        };
        row(&mut rows, "move", file, &to, &note, &main_why);
        let base = base_less(file, &ext);
        let here = dir_of(file);
        let to_dir = dir_of(&to);
        for sib in by_dir.iter().find(|(d, _)| *d == here).map(|(_, l)| l.clone()).unwrap_or_default() {
            let sx = extname(&sib);
            if !SIDECARS.contains(&sx.to_lowercase().as_str()) {
                continue;
            }
            let stem = base_less(&sib, &sx);
            if stem != base && !stem.starts_with(&format!("{base}.")) {
                continue;
            }
            let from = js::ps(&js::join(Path::new(&here), &[&sib]));
            let last = parts.last().cloned().unwrap_or_default();
            let rest: String = {
                let u: Vec<u16> = stem.encode_utf16().collect();
                String::from_utf16_lossy(&u[js::len16(&base).min(u.len())..])
            };
            let sto = js::ps(&js::join(Path::new(&to_dir), &[&format!("{last}{rest}{sx}")]));
            if sto == from || rows.len() >= MAX_SORT_ROWS {
                continue;
            }
            let blocked = if main_why.is_empty() { clash(&mut taken, &sto, &from) } else { "It stays with its main file.".to_string() };
            row(&mut rows, "move", &from, &sto, &format!("goes with {}", base_of(file)), &blocked);
        }
    }
    let mut wheres: Vec<String> = Vec::new();
    for r in &rules {
        let d = s(r, "dest");
        if !d.is_empty() && !wheres.contains(&d) {
            wheres.push(d);
        }
    }
    let k = rows.len();
    let label = format!("Sort and rename {k} file{} in {dir_s}{}", if k == 1 { "" } else { "s" }, if wheres.is_empty() { String::new() } else { format!(" (some go to {})", wheres.join(", ")) });
    let mut prune = vec![dir_s.clone()];
    prune.extend(wheres);
    Ok(Ok(Plan { action: "sort".into(), label, rows, prune, more, fine, cut }))
}

/// sortSummary: what the brain is told when the plan is empty, or after it ran.
pub fn summary_of(plan: &Plan) -> String {
    let mut bits = Vec::new();
    if plan.fine > 0 {
        bits.push(format!("{} already had the right name", plan.fine));
    }
    if plan.more > 0 {
        bits.push(format!("{} more to do: ask again after this card and they come next", plan.more));
    }
    if plan.cut {
        bits.push(format!("the folder is very big, so only the first {MAX_SEEN} entries were looked at"));
    }
    bits.join("; ")
}

/// sort_files's check: the card, or the plain reason it can't go.
pub fn check(env: &Env, m: &crate::Machine, args: &Value, now: i64) -> Built<Result<(Plan, Value), String>> {
    let plan = match plan_sort(env, m, args, now)? {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    if plan.rows.is_empty() {
        return Ok(Err(format!("Nothing to rename there{}.", if plan.fine > 0 { format!(": {}", summary_of(&plan)) } else { " (no files match the naming rules that are on)".into() })));
    }
    let mut card = plan.card();
    if plan.more > 0 {
        card["text"] = json!(format!("{} {} more after this; ask again for the next lot.", card["text"].as_str().unwrap_or(""), plan.more));
    }
    Ok(Ok((plan, card)))
}

/// sort_files's answer once the job ran.
pub fn run_result(plan: &Plan, a: &hands_files::Applied) -> (String, Value) {
    let mut lines = vec![format!("{}: {} done.", plan.label, a.done.len())];
    if !a.failed.is_empty() {
        let shown: Vec<String> = a.failed.iter().take(20).map(|(r, why)| format!("{} ({why})", r.from)).collect();
        lines.push(format!("Not done: {}{}", shown.join("; "), if a.failed.len() > 20 { format!("; and {} more", a.failed.len() - 20) } else { String::new() }));
    }
    let skipped = plan.rows.len() - a.done.len() - a.failed.len();
    if skipped > 0 {
        lines.push(format!("{skipped} left as they were (blocked or not ticked)."));
    }
    let extra = summary_of(plan);
    if !extra.is_empty() {
        lines.push(format!("Also: {extra}."));
    }
    if let Some(j) = &a.job {
        lines.push(format!("Undo id: {} (the user can also press Undo).", j["id"].as_str().unwrap_or("")));
    }
    let ev = json!({
        "type": "files-done",
        "job": a.job.as_ref().map(|j| json!({ "id": j["id"], "label": j["label"] })),
        "done": a.done.len(),
        "failed": a.failed.iter().map(|(r, why)| json!({ "from": r.from, "why": why })).collect::<Vec<_>>(),
    });
    (lines.join("\n"), ev)
}

/// sort_files's Hand check.
pub fn sort_off(env: &Env) -> Option<String> {
    let os = match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    };
    (!hands::hand_on(&env.cfg, "sort", os)).then(|| hands::hand_off_why(&env.cfg, "sort", os))
}

pub fn summary(args: &Value) -> String {
    let f = args.get("folder").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "?".into());
    format!("sort and rename in {f}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_they_are() {
        let ep = parse_name("Some.Show.S01E02.1080p.WEB-DL", "video");
        assert_eq!(ep["show"], "Some Show");
        assert_eq!(ep["season"], "1");
        assert_eq!(ep["episode"], "2");
        assert_eq!(ep["title"], "");
        let film = parse_name("The.Film.2019.1080p", "video");
        assert_eq!((film["title"].as_str(), film["year"].as_str()), (Some("The Film"), Some("2019")));
        let song = parse_name("01 - Alone", "audio");
        assert_eq!((song["track"].as_str(), song["title"].as_str()), (Some("1"), Some("Alone")));
        let song = parse_name("03 Lights Band - Night Song", "audio");
        assert_eq!((song["track"].as_str(), song["artist"].as_str(), song["title"].as_str()), (Some("3"), Some("Lights Band"), Some("Night Song")));
    }

    #[test]
    fn numbers_sort_by_value() {
        let mut v = vec!["Track 10", "Track 9", "track 2", "Alpha", "a b"];
        v.sort_by_key(|n| numeric_key(n).unwrap());
        assert_eq!(v, vec!["a b", "Alpha", "track 2", "Track 9", "Track 10"]);
        assert_eq!(numeric_key("x01"), numeric_key("x1"), "leading zeros count for nothing");
        assert!(numeric_key("é").is_none());
    }

    #[test]
    fn parse_int_as_javascript() {
        assert_eq!(int_text("2/10"), "2");
        assert_eq!(int_text("x"), "");
        assert_eq!(int_text("0"), "");
        assert_eq!(int_text(" 07"), "7");
    }
}
