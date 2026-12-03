// The reference shelf, read from Bob's files: GET /api/refs (refs-routes.js with refs.js RefShelf list and info). The
// pictures' size and turn come from their own headers, read as imageinfo.js reads them (PNG, JPEG with its EXIF turn,
// WebP), with no image library.

use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::Path;

/// Node's Buffer.toString('ascii', a, b) compared with `want`: the range cut to the buffer, each byte's high bit off.
fn ascii_is(buf: &[u8], a: usize, b: usize, want: &str) -> bool {
    let a = a.min(buf.len());
    let b = b.clamp(a, buf.len());
    buf[a..b].iter().map(|x| x & 0x7f).eq(want.bytes())
}

fn u16be(buf: &[u8], o: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(buf.get(o..o + 2)?.try_into().ok()?)))
}
fn u16le(buf: &[u8], o: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(buf.get(o..o + 2)?.try_into().ok()?)))
}
fn u32be(buf: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(buf.get(o..o + 4)?.try_into().ok()?))
}
fn u32le(buf: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(o..o + 4)?.try_into().ok()?))
}
fn u24le(buf: &[u8], o: usize) -> Option<u32> {
    let b = buf.get(o..o + 3)?;
    Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
}

/// imageinfo.js exifTurn: the orientation tag (0x0112) in the first IFD of an EXIF block, 1 when there is none.
fn exif_turn(buf: &[u8], start: usize, len: i64) -> u32 {
    let end = (start as i64 + len).min(buf.len() as i64);
    let le = ascii_is(buf, start, start + 2, "II");
    let u16_ = |o: usize| if le { u16le(buf, o) } else { u16be(buf, o) };
    let u32_ = |o: usize| if le { u32le(buf, o) } else { u32be(buf, o) };
    let run = || -> Option<u32> {
        let ifd = start + u32_(start + 4)? as usize;
        let n = u16_(ifd)?;
        for k in 0..n as usize {
            let e = ifd + 2 + k * 12;
            if (e + 12) as i64 > end {
                break;
            }
            if u16_(e)? == 0x0112 {
                let v = u16_(e + 8)?;
                return Some(if (1..=8).contains(&v) { v } else { 1 });
            }
        }
        Some(1)
    };
    run().unwrap_or(1)
}

/// imageinfo.js jpeg: walks the markers up to the pixel data. None where Node's reads would throw.
fn jpeg(buf: &[u8]) -> Option<(u32, u32, u32)> {
    let (mut w, mut h, mut turn) = (0, 0, 1);
    let mut i = 2usize;
    while i + 4 <= buf.len() {
        if buf[i] != 0xff {
            i += 1;
            continue;
        }
        let m = buf[i + 1];
        if m == 0xff {
            i += 1;
            continue;
        }
        if m == 0xd8 || (0xd0..=0xd7).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        if m == 0xd9 || m == 0xda {
            break;
        }
        let len = u16be(buf, i + 2)? as usize;
        let seg = i + 4;
        if m == 0xe1 && ascii_is(buf, seg, seg + 4, "Exif") {
            let t = exif_turn(buf, seg + 6, len as i64 - 8);
            turn = if t != 0 { t } else { turn };
        }
        if (0xc0..=0xcf).contains(&m) && m != 0xc4 && m != 0xc8 && m != 0xcc && seg + 5 <= buf.len() {
            h = u16be(buf, seg + 1)?;
            w = u16be(buf, seg + 3)?;
        }
        i = seg + len - 2;
    }
    Some((w, h, turn))
}

/// imageinfo.js webp.
fn webp(buf: &[u8]) -> Option<(u32, u32)> {
    if ascii_is(buf, 12, 16, "VP8X") {
        return Some((1 + u24le(buf, 24)?, 1 + u24le(buf, 27)?));
    }
    if ascii_is(buf, 12, 16, "VP8L") {
        let b = u32le(buf, 21)?;
        return Some(((b & 0x3fff) + 1, ((b >> 14) & 0x3fff) + 1));
    }
    if ascii_is(buf, 12, 16, "VP8 ") {
        return Some((u16le(buf, 26)? & 0x3fff, u16le(buf, 28)? & 0x3fff));
    }
    Some((0, 0))
}

/// imageinfo.js imageInfo: (width, height, turn) as the picture is shown, or None for what isn't a known picture.
pub fn image_info(buf: &[u8]) -> Option<(u32, u32, u32)> {
    if buf.len() < 16 {
        return None;
    }
    if buf[0] == 0x89 && ascii_is(buf, 1, 4, "PNG") {
        return Some((u32be(buf, 16)?, u32be(buf, 20)?, 1));
    }
    if buf[0] == 0xff && buf[1] == 0xd8 {
        let (w, h, turn) = jpeg(buf)?;
        return Some(if turn >= 5 { (h, w, turn) } else { (w, h, turn) });
    }
    if ascii_is(buf, 0, 4, "RIFF") && ascii_is(buf, 8, 12, "WEBP") {
        let (w, h) = webp(buf)?;
        return Some((w, h, 1));
    }
    None
}

/// imageinfo.js imageInfoOf: the first 256 KB of the file.
pub fn image_info_of(f: &Path) -> Option<(u32, u32, u32)> {
    let mut buf = vec![];
    std::fs::File::open(f).ok()?.take(256 * 1024).read_to_end(&mut buf).ok()?;
    image_info(&buf)
}

/// Node's TypeError for path.join given something that isn't text.
fn path_type_error(v: Option<&Value>) -> String {
    let got = match v {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => format!("type boolean ({b})"),
        Some(Value::Number(n)) => format!("type number ({})", js::num_text(n.as_f64().unwrap_or(f64::NAN))),
        Some(Value::Array(_)) => "an instance of Array".into(),
        Some(Value::Object(_)) => "an instance of Object".into(),
        Some(Value::String(_)) => unreachable!(),
    };
    format!("The \"path\" argument must be of type string. Received {got}")
}

/// refs.js list mapped as GET /api/refs answers it: each entry with its size and turn and its address. Node fills a
/// size it had to read into refs.json; this only reads. Err is the error Node answers 500 with.
pub fn refs_view(cfg: &Value) -> Result<Value, String> {
    let dir = Path::new(&js::string_or_empty(get(cfg, "innDir"))).join("references");
    let list = match js::read_json_strict(&dir.join("refs.json")) {
        None => return Ok(json!([])),
        Some(Value::Array(a)) => a,
        Some(Value::Null) => return Err("Cannot read properties of null (reading 'map')".into()),
        Some(_) => return Err("brain.refs.list(...).map is not a function".into()),
    };
    let mut out = vec![];
    for r in &list {
        if r.is_null() {
            return Err("Cannot read properties of null (reading 'width')".into());
        }
        let (w, h, t) = if truthy(r.get("width")) && truthy(r.get("turn")) {
            (r.get("width").cloned(), r.get("height").cloned(), r.get("turn").cloned())
        } else {
            let file = match r.get("file") {
                Some(Value::String(f)) if r.is_object() => f.clone(),
                v => return Err(path_type_error(if r.is_object() { v } else { None })),
            };
            // path.join puts the name under the folder even when it starts with a slash.
            let rel = file.trim_start_matches(|c| c == '/' || (cfg!(windows) && c == '\\'));
            let (w, h, t) = image_info_of(&js::resolve(&dir.join(rel))).unwrap_or((0, 0, 1));
            (Some(json!(w)), Some(json!(h)), Some(json!(t)))
        };
        let mut o: Map<String, Value> = js::spread(Some(r));
        for (k, v) in [("width", w), ("height", h), ("turn", t)] {
            match v {
                Some(v) => {
                    o.insert(k.into(), v);
                }
                None => {
                    o.shift_remove(k);
                }
            }
        }
        o.insert("url".into(), json!(format!("/refs/{}", js::string(r.get("file")))));
        out.push(Value::Object(o));
    }
    Ok(Value::Array(out))
}

/// GET /api/refs.
pub fn get_refs(b: &Brain, _c: &Call) -> Reply {
    match refs_view(&b.cfg()) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(500, &e),
    }
}
