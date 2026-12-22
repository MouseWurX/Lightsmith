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

// ---- The shelf as Bob's brain uses it (refs.js RefShelf): list, describe, find, add, setSeen, base64 -------------

/// refs.js KINDS.
pub const KINDS: &[&str] = &["character", "scene", "style", "object", "chat"];
const MAX_BYTES: usize = 15_000_000;

fn shelf_dir(inn: &Path) -> std::path::PathBuf {
    inn.join("references")
}

/// refs.js list: refs.json as it is, or nothing.
pub fn shelf_list(inn: &Path) -> Vec<Value> {
    std::fs::read(shelf_dir(inn).join("refs.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

fn shelf_save(inn: &Path, list: &[Value]) -> std::io::Result<()> {
    let dir = shelf_dir(inn);
    std::fs::create_dir_all(&dir)?;
    let f = dir.join("refs.json");
    let part = dir.join("refs.json.part");
    std::fs::write(&part, crate::agent::file_tools::json_spaced(&Value::Array(list.to_vec()), 2))?;
    // Kept with the turn's changes, so Undo puts the shelf back (saving.js writeJsonAtomic).
    crate::agent::turn_changes::before_change(&f);
    std::fs::rename(&part, &f)?;
    crate::agent::turn_changes::after_change(&f);
    Ok(())
}

fn name_of(r: &Value) -> String {
    js::string(r.get("name"))
}

/// refs.js describe: the short list for the system prompt (pictures saved on purpose; chat pictures stay out), or "".
pub fn describe(inn: &Path) -> String {
    let shelf: Vec<Value> = shelf_list(inn).into_iter().filter(|r| r.get("kind").and_then(Value::as_str) != Some("chat")).collect();
    if shelf.is_empty() {
        return String::new();
    }
    let from = shelf.len().saturating_sub(40);
    let lines: Vec<String> = shelf[from..]
        .iter()
        .map(|r| {
            let notes = js::string_or_empty(r.get("notes"));
            let seen = js::string_or_empty(r.get("seen"));
            format!(
                "- {} ({}){}{}",
                name_of(r),
                js::string(r.get("kind")),
                if notes.is_empty() { String::new() } else { format!(": {notes}") },
                if seen.is_empty() { String::new() } else { format!(" [looks like: {}]", js::slice(&seen, 200)) }
            )
        })
        .collect();
    format!("Reference shelf (pictures saved for you; use the name in make_image or make_video):\n{}", lines.join("\n"))
}

/// refs.js find: by id, then by whole name, then by part of the name (case-insensitive).
pub fn find(inn: &Path, id_or_name: &str) -> Option<Value> {
    let q = js::trim(id_or_name).to_lowercase();
    if q.is_empty() {
        return None;
    }
    let list = shelf_list(inn);
    let named = |r: &&Value| name_of(r).to_lowercase();
    list.iter()
        .find(|r| r.get("id").and_then(Value::as_str) == Some(q.as_str()))
        .or_else(|| list.iter().find(|r| named(r) == q))
        .or_else(|| list.iter().find(|r| named(r).contains(&q)))
        .cloned()
}

/// refs.js update: a new name, kind or note for a picture on the shelf.
pub fn update(inn: &Path, id: &str, name: &str, kind: &str, notes: Option<&str>) -> Result<(), String> {
    let mut list = shelf_list(inn);
    let is = |r: &Value| r.get("id").and_then(Value::as_str) == Some(id);
    let n = js::slice(js::trim(name), 60);
    if !n.is_empty() && list.iter().any(|r| !is(r) && name_of(r).to_lowercase() == n.to_lowercase()) {
        return Err(format!("There's already a reference called {n}."));
    }
    let r = list.iter_mut().find(|r| is(r)).ok_or("No such reference.")?;
    if !n.is_empty() {
        r["name"] = json!(n);
    }
    if KINDS.contains(&kind) {
        r["kind"] = json!(kind);
    }
    if let Some(t) = notes {
        r["notes"] = json!(js::slice(t, 300));
    }
    shelf_save(inn, &list).map_err(|e| e.to_string())
}

/// save_reference (tools.js): a painted picture onto the shelf, or a picture already there (one attached in the chat)
/// given its name and kind.
pub fn save_reference(env: &crate::agent::Env, args: &Value, now: f64) -> Result<String, String> {
    let get = |k: &str| js::string_or_empty(args.get(k));
    let (picture, name, kind) = (get("picture"), get("name"), get("kind"));
    let inn = &env.home.inn_dir;
    let base = picture.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string();
    let low = base.to_lowercase();
    if [".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| low.ends_with(e)) {
        if let Ok(buf) = std::fs::read(crate::agent::making::find_output(env, &base)) {
            let r = add(inn, &buf, &name, &kind, &get("notes"), now)?;
            return Ok(format!("On the shelf as \"{}\" ({}).", name_of(&r), js::string(r.get("kind"))));
        }
    }
    let r = find(inn, &picture).ok_or_else(|| format!("There's no picture called {picture}."))?;
    update(inn, &js::string(r.get("id")), &name, &kind, args.get("notes").and_then(Value::as_str))?;
    Ok(format!("On the shelf as \"{name}\" ({kind})."))
}

/// refs.js pathOf.
pub fn path_of(inn: &Path, r: &Value) -> std::path::PathBuf {
    shelf_dir(inn).join(js::string(r.get("file")))
}

/// refs.js base64: the picture's bytes as base64, or None when the file is gone.
pub fn base64_of(inn: &Path, r: &Value) -> Option<String> {
    std::fs::read(path_of(inn, r)).ok().map(|b| base64(&b))
}

/// Standard base64 with padding (Buffer.toString('base64')).
pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    out
}

/// refs.js setSeen: what the eyes brain saw in the picture, kept so it isn't looked at again (at most 1500 characters).
pub fn set_seen(inn: &Path, id: &str, text: &str) {
    let mut list = shelf_list(inn);
    let Some(r) = list.iter_mut().find(|r| r.get("id").and_then(Value::as_str) == Some(id)) else { return };
    r["seen"] = json!(js::slice(text, 1500));
    let _ = shelf_save(inn, &list);
}

/// refs.js sniff: the picture's type from its first bytes.
fn sniff(buf: &[u8]) -> Option<&'static str> {
    if buf.len() > 8 && buf[0] == 0x89 && ascii_is(buf, 1, 4, "PNG") {
        Some("png")
    } else if buf.len() > 3 && buf[0] == 0xff && buf[1] == 0xd8 && buf[2] == 0xff {
        Some("jpg")
    } else if buf.len() > 12 && ascii_is(buf, 0, 4, "RIFF") && ascii_is(buf, 8, 12, "WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// refs.js add: a picture onto the shelf (a chat attachment under "chat"). `now` is the clock in milliseconds.
pub fn add(inn: &Path, buf: &[u8], name: &str, kind: &str, notes: &str, now: f64) -> Result<Value, String> {
    if buf.is_empty() {
        return Err("That picture is empty.".into());
    }
    if buf.len() > MAX_BYTES {
        return Err("That picture is too big (15 MB max).".into());
    }
    let Some(ext) = sniff(buf) else { return Err("I can only keep PNG, JPEG or WebP pictures.".into()) };
    let mut list = shelf_list(inn);
    let id: String = crate::agent::live::random_bytes(4).iter().map(|b| format!("{b:02x}")).collect();
    let k = if KINDS.contains(&kind) { kind } else { "chat" };
    let mut n = js::trim(&js::slice(js::trim(name), 60)).to_string();
    if n.is_empty() {
        n = if k == "chat" { format!("Chat picture {}", js::iso_time(now)[..16].replace('T', " ")) } else { format!("Untitled {k}") };
    }
    if list.iter().any(|r| name_of(r).to_lowercase() == n.to_lowercase()) {
        n = format!("{n} ({})", &id[..4]);
    }
    let file = format!("{id}.{ext}");
    let dir = shelf_dir(inn);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(&file), buf).map_err(|e| e.to_string())?;
    let mut r = json!({ "id": id, "name": n, "kind": k, "notes": js::slice(notes, 300), "file": file, "added": js::iso_time(now)[..10].to_string() });
    if let Some((w, h, t)) = image_info(buf) {
        r["width"] = json!(w);
        r["height"] = json!(h);
        r["turn"] = json!(t);
    }
    list.push(r.clone());
    shelf_save(inn, &list).map_err(|e| e.to_string())?;
    Ok(r)
}

/// POST /api/refs?name=&kind=&notes= with the picture's bytes (refs-routes.js): the new entry with its address.
pub fn post_refs(b: &Brain, c: &Call) -> Reply {
    if c.raw.len() > MAX_BYTES {
        return Reply::err(413, "That picture is too big (15 MB max).");
    }
    let q = |k: &str| c.query.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let inn = Path::new(&js::string_or_empty(get(&b.cfg(), "innDir"))).to_path_buf();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
    match add(&inn, &c.raw, &q("name"), &q("kind"), &q("notes"), now) {
        Ok(mut r) => {
            r["url"] = json!(format!("/refs/{}", js::string(r.get("file"))));
            Reply::ok(r)
        }
        Err(e) => Reply::err(400, &e),
    }
}

/// GET /refs/<id>.<png|jpg|webp>: a picture on the shelf.
pub fn get_ref_file(b: &Brain, c: &Call) -> Reply {
    let Some(f) = c.path.strip_prefix("/refs/").and_then(crate::files::decode_uri_component) else { return Reply::err(404, "not found") };
    let f = f.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let ok = regex::Regex::new(r"^[0-9a-f]{8}\.(png|jpg|webp)$").expect("a fixed pattern").is_match(&f);
    if !ok {
        return Reply::err(404, "not found");
    }
    let inn = Path::new(&js::string_or_empty(get(&b.cfg(), "innDir"))).to_path_buf();
    crate::files::serve_file(&shelf_dir(&inn), &f, &[])
}

#[cfg(test)]
mod shelf_tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];

    #[test]
    fn a_chat_picture_lands_on_the_shelf_and_only_saved_ones_are_described() {
        let inn = std::env::temp_dir().join(format!("ls-shelf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&inn);
        let now = 1_773_469_560_000.0; // 2026-03-14 06:26 UTC
        assert_eq!(add(&inn, b"GIF89a", "", "chat", "", now).unwrap_err(), "I can only keep PNG, JPEG or WebP pictures.");
        let r = add(&inn, PNG, "", "chat", "", now).unwrap();
        assert_eq!(r["name"], "Chat picture 2026-03-14 06:26");
        assert_eq!((r["width"].clone(), r["kind"].clone()), (json!(1), json!("chat")));
        assert_eq!(describe(&inn), "");
        let mia = add(&inn, PNG, "Mia", "character", "red scarf", now).unwrap();
        set_seen(&inn, mia["id"].as_str().unwrap(), "A girl.");
        assert_eq!(describe(&inn), "Reference shelf (pictures saved for you; use the name in make_image or make_video):\n- Mia (character): red scarf [looks like: A girl.]");
        assert_eq!(find(&inn, "mi").unwrap()["id"], mia["id"]);
        assert_eq!(base64_of(&inn, &mia).unwrap(), base64(PNG));
        assert_eq!(base64(b"Ma"), "TWE=");
        let _ = std::fs::remove_dir_all(&inn);
    }

    #[test]
    fn the_save_reference_tool_keeps_a_painted_picture_or_names_one_already_there() {
        let d = std::env::temp_dir().join(format!("ls-save-ref-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("made")).unwrap();
        std::fs::write(d.join("made/mia-1.png"), PNG).unwrap();
        let mut env = crate::agent::Env::test(json!({ "painterDir": js::ps(&d.join("made")) }));
        env.home.inn_dir = d.clone();
        let save = |a: Value| save_reference(&env, &a, 1_773_469_560_000.0);
        assert_eq!(save(json!({ "picture": "mia-1.png", "name": "Mia", "kind": "character" })).unwrap(), "On the shelf as \"Mia\" (character).");
        assert_eq!(save(json!({ "picture": "mia", "name": "Mia Rose", "kind": "character", "notes": "red scarf" })).unwrap(), "On the shelf as \"Mia Rose\" (character).");
        assert_eq!(find(&d, "mia rose").unwrap()["notes"], "red scarf");
        assert_eq!(save(json!({ "picture": "ghost.png", "name": "G", "kind": "style" })).unwrap_err(), "There's no picture called ghost.png.");
        add(&d, PNG, "Tom", "character", "", 0.0).unwrap();
        assert_eq!(save(json!({ "picture": "tom", "name": "mia rose", "kind": "character" })).unwrap_err(), "There's already a reference called mia rose.");
        let _ = std::fs::remove_dir_all(&d);
    }
}
