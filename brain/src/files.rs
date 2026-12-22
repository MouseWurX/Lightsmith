// The files Bob mentions and makes, as files-routes.js answers: POST /api/file/info and GET /api/file/peek (files.js
// describe and peek), GET /api/made (made.js Made.list), GET /api/home (home.js homeView), and the routes that send a
// file's own bytes: GET /api/file, /images/<name> (server.js serveFile), GET /api/thumb (thumbs.js thumbFor) and GET
// /api/song (a song's player, wave.js).

use crate::config::clean_dir;
use crate::hands::{self, Cx};
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const PEEK_MAX: u64 = 256 * 1024;
pub(crate) const OPEN_OK: &[&str] = &[".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tif", ".tiff", ".wav", ".mp3", ".ogg", ".flac", ".m4a", ".mp4", ".webm", ".mov", ".mkv", ".avi", ".txt", ".md", ".csv", ".tsv", ".json", ".log", ".pdf", ".docx", ".xlsx", ".pptx", ".odt", ".ods", ".odp", ".rtf", ".glb", ".gltf", ".obj", ".fbx", ".stl", ".psd", ".kra", ".xcf"];
const TEXT_EXT: &[&str] = &[".txt", ".md", ".csv", ".tsv", ".json", ".log", ".html", ".htm", ".css", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".py", ".c", ".h", ".cpp", ".hpp", ".cs", ".rs", ".java", ".kt", ".kts", ".gradle", ".xml", ".yml", ".yaml", ".ini", ".cfg", ".toml", ".ps1", ".bat", ".cmd", ".sh", ".lua", ".gd", ".sql", ".svg", ".srt", ".vtt", ".scad"];

fn s(cfg: &Value, k: &str) -> String {
    js::string_or_empty(get(cfg, k))
}

/// path.basename on this system.
fn basename(p: &str) -> String {
    let seps: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let t = p.trim_end_matches(seps);
    t.rsplit(seps).next().unwrap_or("").to_string()
}

/// path.extname: from the last dot of the name, unless the name starts with it.
fn extname(p: &str) -> String {
    let b = basename(p);
    match b.rfind('.') {
        Some(i) if i > 0 => b[i..].to_string(),
        _ => String::new(),
    }
}

/// encodeURIComponent.
pub fn encode_uri_component(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// decodeURIComponent, or None where Node throws "URI malformed".
pub(crate) fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3).and_then(|x| u8::from_str_radix(x, 16).ok())?;
            out.push(h);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// config.js outputDirs: where Bob saves what he makes (the painter's folder, the default one, the Save folder and the
/// ones used before), each once.
pub(crate) fn output_dirs(cfg: &Value, m: &Machine) -> Vec<String> {
    let mut all: Vec<Value> = ["painterDir", "defaultPainterDir", "saveDir"].iter().map(|k| cfg.get(*k).cloned().unwrap_or(Value::Null)).collect();
    all.extend(cfg.get("saveDirsUsed").and_then(Value::as_array).cloned().unwrap_or_default());
    let mut seen: Vec<String> = vec![];
    let mut out = vec![];
    for d in all.iter().map(|v| clean_dir(Some(v))).filter(|d| !d.is_empty()) {
        let k = norm(m, &d);
        if !seen.contains(&k) {
            seen.push(k);
            out.push(d);
        }
    }
    out
}

/// config.js norm, through the Hands' copy (is_inside of a path with itself).
fn norm(m: &Machine, p: &str) -> String {
    let r = js::ps(&js::resolve(Path::new(p)));
    if m.os() == "win" {
        r.to_lowercase()
    } else {
        r
    }
}

/// config.js findOutput: the first output folder that has a file of that name, else the painter's folder.
pub(crate) fn find_output(cfg: &Value, m: &Machine, name: &str) -> PathBuf {
    let base = basename(name);
    for d in output_dirs(cfg, m) {
        let f = Path::new(&d).join(&base);
        if f.exists() {
            return f;
        }
    }
    Path::new(&s(cfg, "painterDir")).join(base)
}

/// files.js resolveMention: a path from a reply as a full path, or None. Err is Node's "URI malformed".
pub(crate) fn resolve_mention(cfg: &Value, m: &Machine, p: &Value) -> Result<Option<PathBuf>, String> {
    let raw = if truthy(Some(p)) { js::string(Some(p)) } else { String::new() };
    let t = js::trim(&raw);
    let t = t.trim_start_matches(['"', '\'', '`']).trim_end_matches(['"', '\'', '`', '.', ',', ';', ':', '!', '?', ')']);
    if t.is_empty() || js::len16(t) > 1000 || t.contains('\0') {
        return Ok(None);
    }
    let lower = t.to_ascii_lowercase();
    let drive = t.len() >= 3 && t.as_bytes()[0].is_ascii_alphabetic() && t.as_bytes()[1] == b':' && matches!(t.as_bytes()[2], b'\\' | b'/');
    let abs = |x: &str| if cfg!(windows) { x.starts_with(['/', '\\']) || drive } else { x.starts_with('/') };
    let full: String = if let Some(rest) = t.strip_prefix("/images/") {
        let name = decode_uri_component(rest.split('?').next().unwrap_or("")).ok_or("URI malformed")?;
        js::ps(&find_output(cfg, m, &name))
    } else if lower.starts_with("inn/") || lower.starts_with("inn\\") {
        js::ps(&Path::new(&s(cfg, "agentDir")).join(format!("inn{}", &t[3..])))
    } else if !abs(t) && !drive {
        js::ps(&find_output(cfg, m, t))
    } else {
        t.to_string()
    };
    let sep = std::path::MAIN_SEPARATOR;
    let full = full.replace(['\\', '/'], &sep.to_string());
    // A path still not whole here would be resolved from Node's working folder; it is never inside Bob's folders.
    if !Path::new(&full).is_absolute() {
        return Ok(None);
    }
    Ok(Some(js::resolve(Path::new(&full))))
}

/// files.js allowedFile: inside Bob's inn, an output folder, a readable folder or a project; never a secret, and
/// never his settings file.
pub(crate) fn allowed_file(b: &Brain, cfg: &Value, file: &Path) -> bool {
    // A path that isn't whole is resolved from Node's working folder, which holds none of these.
    if !file.is_absolute() {
        return false;
    }
    let mut roots = vec![s(cfg, "innDir")];
    roots.extend(output_dirs(cfg, &b.machine));
    roots.extend(cfg.get("readRoots").and_then(Value::as_array).into_iter().flatten().map(|v| js::string(Some(v))));
    roots.extend(cfg.get("projects").and_then(Value::as_object).into_iter().flatten().map(|(_, v)| js::string(Some(v))));
    roots.retain(|r| !r.is_empty());
    let f = js::ps(file);
    if !hands::inside_any(&b.machine, &roots, &f) {
        return false;
    }
    let cx = Cx { cfg, m: &b.machine, config_file: b.home.config_file.clone() };
    if hands::is_sensitive(&cx, &f) {
        return false;
    }
    js::resolve(file) != js::resolve(&Path::new(&s(cfg, "agentDir")).join("inn").join("bob").join("settings.json"))
}

/// files.js describe: what the chat shows for a mention. Err is Node's error for a mention it can't decode.
pub fn describe(b: &Brain, cfg: &Value, p: &Value) -> Result<Value, String> {
    let Some(file) = resolve_mention(cfg, &b.machine, p)? else { return Ok(json!({ "ok": false })) };
    if !allowed_file(b, cfg, &file) {
        return Ok(json!({ "ok": false }));
    }
    let f = js::ps(&file);
    let Ok(st) = std::fs::metadata(&file) else { return Ok(json!({ "ok": false, "missing": true, "name": basename(&f) })) };
    let ext = extname(&f).to_lowercase();
    let dir = st.is_dir();
    let kind = if [".png", ".jpg", ".jpeg", ".webp", ".gif"].contains(&ext.as_str()) {
        "image"
    } else if [".wav", ".mp3", ".ogg", ".flac", ".m4a"].contains(&ext.as_str()) {
        "audio"
    } else if [".mp4", ".webm", ".mov"].contains(&ext.as_str()) {
        "video"
    } else if dir {
        "folder"
    } else if TEXT_EXT.contains(&ext.as_str()) {
        "text"
    } else {
        "file"
    };
    Ok(json!({
        "ok": true, "kind": kind, "name": basename(&f), "path": f, "bytes": if dir { 0 } else { st.len() },
        "url": if dir { String::new() } else { format!("/api/file?path={}", encode_uri_component(&f)) },
        "canOpen": dir || OPEN_OK.contains(&ext.as_str()),
    }))
}

/// Inside Bob's inn folder: what a phone or another Bob may see.
pub(crate) fn in_inn(cfg: &Value, path: &str) -> bool {
    let inn = js::ps(&js::resolve(Path::new(&s(cfg, "innDir"))));
    path.starts_with(&format!("{inn}{}", std::path::MAIN_SEPARATOR))
}

/// POST /api/file/info { paths }: what the chat shows for each of the first 20 mentions. The path only to this
/// computer itself.
pub fn post_file_info(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let paths = c.body.as_ref().and_then(|x| x.get("paths")).filter(|v| truthy(Some(v)));
    let list: Vec<Value> = match paths {
        Some(Value::Array(a)) => a.clone(),
        Some(x) => vec![x.clone()],
        None => vec![],
    };
    let mut out = vec![];
    for x in list.iter().take(20) {
        let d = match describe(b, &cfg, x) {
            Ok(d) => d,
            Err(e) => return Reply::err(500, &e),
        };
        let mut o = Map::new();
        o.insert("mention".into(), json!(js::slice(&js::string(Some(x)), 1000)));
        for (k, v) in d.as_object().into_iter().flatten() {
            o.insert(k.clone(), v.clone());
        }
        if !c.local {
            o.remove("path");
        }
        out.push(Value::Object(o));
    }
    Reply::ok(json!(out))
}

/// GET /api/file/peek?path=&max=: the start of a text file (at most 256 KB, read as UTF-8).
pub fn get_file_peek(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let not_found = || Reply::err(404, "not found");
    let d = match describe(b, &cfg, &json!(c.q("path").unwrap_or(""))) {
        Ok(d) => d,
        Err(e) => return Reply::err(500, &e),
    };
    let path = d["path"].as_str().unwrap_or("").to_string();
    if d["ok"] != true || (!c.local && !in_inn(&cfg, &path)) || d["kind"] != "text" {
        return not_found();
    }
    let max = c.q("max").map(js::str_number).filter(|n| *n != 0.0 && !n.is_nan()).unwrap_or(PEEK_MAX as f64);
    let bytes = d["bytes"].as_u64().unwrap_or(0);
    let n = (bytes as f64).min(1f64.max(max.min(PEEK_MAX as f64))).max(0.0) as u64;
    let Ok(mut f) = std::fs::File::open(&path) else { return Reply::err(500, &format!("EACCES: permission denied, open '{path}'")) };
    let mut buf = vec![0u8; n as usize];
    let mut got = 0;
    while got < buf.len() {
        match std::io::Read::read(&mut f, &mut buf[got..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => got += k,
        }
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    let text = text.trim_end_matches('\u{fffd}').to_string();
    Reply::ok(json!({ "ok": true, "name": d["name"], "ext": extname(&path).to_lowercase(), "text": text, "cut": bytes > n, "bytes": bytes }))
}

// ---------------------------------------------------------------- a file's own bytes (server.js serveFile)

/// server.js TYPES: the content type for a file's extension (lower case); anything else is application/octet-stream.
pub fn type_for(ext: &str) -> &'static str {
    match ext {
        ".html" => "text/html; charset=utf-8",
        ".js" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        ".json" => "application/json",
        ".webmanifest" => "application/manifest+json",
        ".png" => "image/png",
        ".webm" => "video/webm",
        ".mp4" => "video/mp4",
        ".avi" => "video/x-msvideo",
        ".svg" => "image/svg+xml",
        ".mmd" | ".scad" | ".txt" | ".md" | ".csv" | ".log" => "text/plain; charset=utf-8",
        ".stl" => "model/stl",
        ".glb" => "model/gltf-binary",
        ".obj" => "model/obj",
        ".ico" => "image/x-icon",
        ".woff2" => "font/woff2",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".webp" => "image/webp",
        ".wav" => "audio/wav",
        ".mp3" => "audio/mpeg",
        ".flac" => "audio/flac",
        ".ogg" => "audio/ogg",
        ".gif" => "image/gif",
        ".m4a" => "audio/mp4",
        ".mov" => "video/quicktime",
        ".pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// server.js serveFile(res, dir, rel, extra): the file's bytes with its type, 404 when it is outside `dir` or can't be
/// read (a folder included). Node packs text of 1 KB or more with gzip when the browser asks; this never does.
pub fn serve_file(dir: &Path, rel: &str, extra: &[(&str, &str)]) -> Reply {
    let base = js::resolve(dir);
    let file = js::resolve(&base.join(format!(".{}{rel}", std::path::MAIN_SEPARATOR)));
    if !js::ps(&file).starts_with(&format!("{}{}", js::ps(&base).trim_end_matches(std::path::MAIN_SEPARATOR), std::path::MAIN_SEPARATOR)) {
        return Reply::err(404, "not found");
    }
    let Ok(buf) = std::fs::read(&file) else { return Reply::err(404, "not found") };
    let mut r = Reply::bytes(200, type_for(&extname(&js::ps(&file)).to_lowercase()), buf);
    for (k, v) in extra {
        r = r.header(k, v);
    }
    r
}

/// The parent folder, as path.dirname gives it.
fn dirname(p: &str) -> PathBuf {
    Path::new(p).parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(p))
}

/// GET /api/file?path=: a file Bob mentioned, shown and never run (a sandbox with no scripts). Over the home network
/// only what is in the inn.
pub fn get_file(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let d = match describe(b, &cfg, &json!(c.q("path").unwrap_or(""))) {
        Ok(d) => d,
        Err(e) => return Reply::err(500, &e),
    };
    let path = d["path"].as_str().unwrap_or("").to_string();
    if d["ok"] != true || d["kind"] == "folder" || (!c.local && !in_inn(&cfg, &path)) {
        return Reply::err(404, "not found");
    }
    serve_file(&dirname(&path), &basename(&path), &[("content-security-policy", "sandbox; default-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline'")])
}

/// GET /images/<name>: a picture (or anything) Bob saved, from where he saves now, his own folder or an older pick.
/// Over the home network, a folder the person picked gives out only what Bob made there.
pub fn get_image(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let Some(name) = c.path.strip_prefix("/images/").and_then(decode_uri_component) else { return Reply::err(500, "URI malformed") };
    let f = js::ps(&find_output(&cfg, &b.machine, &name));
    if !c.local {
        let own = js::resolve(Path::new(&s(&cfg, "defaultPainterDir")));
        let made = matches!(made_entry(&cfg, &f), Ok(Some(_)));
        if js::resolve(&dirname(&f)) != own && !made {
            return Reply::err(404, "not found");
        }
    }
    serve_file(&dirname(&f), &basename(&f), &[])
}

/// made.js find by path (has, songInfo): the Made by Bob entry for a file, or None. Err is Node's TypeError for an
/// entry without a path (path.resolve throws on it), as in made_list.
fn made_entry(cfg: &Value, file: &str) -> Result<Option<Value>, String> {
    let list = match js::read_json_strict(&Path::new(&s(cfg, "dataDir")).join("made.json")) {
        Some(Value::Array(a)) => a,
        _ => return Ok(None),
    };
    let key = js::ps(&js::resolve(Path::new(file))).to_lowercase();
    for x in list {
        let p = match x.get("path") {
            Some(Value::String(p)) => p.clone(),
            None if x.is_object() => return Err("The \"paths[0]\" argument must be of type string. Received undefined".into()),
            Some(_) if x.is_object() => return Err("The \"paths[0]\" argument must be of type string.".into()),
            _ => return Err("Cannot read properties of null (reading 'path')".into()),
        };
        // A path that isn't whole is resolved from Node's working folder, which holds nothing Bob made.
        if !Path::new(&p).is_absolute() {
            continue;
        }
        if js::ps(&js::resolve(Path::new(&p))).to_lowercase() == key {
            return Ok(Some(x));
        }
    }
    Ok(None)
}

/// GET /api/song?path=&bars=: a song's player, its title, style and lyrics from the Made by Bob list and the bars of
/// its shape. Over the home network, only what is in the inn or on the Made list.
pub fn get_song(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let d = match describe(b, &cfg, &json!(c.q("path").unwrap_or(""))) {
        Ok(d) => d,
        Err(e) => return Reply::err(500, &e),
    };
    let path = d["path"].as_str().unwrap_or("").to_string();
    let not_found = || Reply::err(404, "not found");
    if d["ok"] != true || d["kind"] != "audio" {
        return not_found();
    }
    if !c.local && !in_inn(&cfg, &path) {
        match made_entry(&cfg, &path) {
            Ok(Some(_)) => {}
            Ok(None) => return not_found(),
            Err(e) => return Reply::err(500, &e),
        }
    }
    let bars = c.q("bars").map(js::str_number).unwrap_or(0.0);
    let (seconds, peaks) = crate::wave::wave_peaks(Path::new(&path), bars);
    let song = match made_entry(&cfg, &path) {
        Ok(x) => x.and_then(|x| x.get("song").cloned()).filter(|s| truthy(Some(s))),
        Err(e) => return Reply::err(500, &e),
    };
    let mut o = Map::new();
    o.insert("ok".into(), json!(true));
    o.insert("name".into(), d["name"].clone());
    o.insert("bytes".into(), d["bytes"].clone());
    for (k, v) in js::spread(song.as_ref()) {
        o.insert(k, v);
    }
    o.insert("seconds".into(), seconds.map(js::num).unwrap_or(Value::Null));
    o.insert("peaks".into(), peaks.map(|p| json!(p.into_iter().map(js::num).collect::<Vec<_>>())).unwrap_or(Value::Null));
    Reply::ok(Value::Object(o))
}

const THUMB_SIZE: u32 = 192;
const THUMB_KEEP: usize = 2000;

/// thumbs.js canThumb: a picture or a clip.
fn can_thumb(name: &str) -> bool {
    thumb_picture(name) || thumb_clip(name)
}
fn thumb_picture(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"].iter().any(|x| n.ends_with(x))
}
fn thumb_clip(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [".mp4", ".webm", ".mov"].iter().any(|x| n.ends_with(x))
}

/// fs.Stats.mtimeMs.
fn stat_mtime_ms(st: &std::fs::Metadata) -> f64 {
    st.modified()
        .ok()
        .map(|t| match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as f64 * 1000.0 + d.subsec_nanos() as f64 / 1e6,
            Err(e) => -(e.duration().as_secs() as f64 * 1000.0 + e.duration().subsec_nanos() as f64 / 1e6),
        })
        .unwrap_or(0.0)
}

/// thumbs.js thumbKey: the cache name for one file, from its path, size and last change.
pub fn thumb_key(file: &Path, st: &std::fs::Metadata) -> String {
    let key = format!("{}|{}|{}", js::ps(&js::resolve(file)).to_lowercase(), st.len(), js::num_text(js::round(stat_mtime_ms(st))));
    crate::hash::sha1_hex(key.as_bytes())[..24].to_string()
}

/// office.js findFfmpeg: BOB_FFMPEG, Bob's own copy, then the PATH.
fn find_ffmpeg(cfg: &Value, m: &Machine) -> Option<PathBuf> {
    if let Some(f) = m.env("BOB_FFMPEG").filter(|f| !f.is_empty() && Path::new(f).exists()) {
        return Some(PathBuf::from(f));
    }
    let exe = if m.os() == "win" { "ffmpeg.exe" } else { "ffmpeg" };
    let agent = s(cfg, "agentDir");
    for d in [Path::new(&agent).join("ffmpeg"), Path::new(&agent).join("ffmpeg").join("bin")] {
        if d.join(exe).exists() {
            return Some(d.join(exe));
        }
    }
    let path = m.env("PATH").or_else(|| m.env("Path")).unwrap_or("");
    let delim = if m.os() == "win" { ';' } else { ':' };
    path.split(delim).filter(|d| !d.is_empty()).map(|d| Path::new(d).join(exe)).find(|f| f.exists())
}

/// thumbs.js tidy: the oldest-used thumbnails go once there are more than `keep`.
fn tidy_thumbs(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut aged: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".png"))
        .filter_map(|e| e.metadata().ok().map(|m| (m.accessed().unwrap_or(std::time::UNIX_EPOCH), e.path())))
        .collect();
    if aged.len() <= keep {
        return;
    }
    aged.sort_by_key(|(t, _)| *t);
    let n = aged.len() - keep;
    for (_, f) in aged.into_iter().take(n) {
        let _ = std::fs::remove_file(f);
    }
}

/// thumbs.js thumbFor: the thumbnail's file, made on first ask and read from the cache after, or why there is none.
/// Pictures are shrunk by Bob's own window (Electron's image code) in Node; Lightsmith has no image code, so a picture
/// gets a thumbnail only once one is in the cache, as Node without its window. A clip's first second comes from FFmpeg.
fn thumb_for(b: &Brain, cfg: &Value, file: &Path) -> Result<PathBuf, String> {
    let st = std::fs::metadata(file).map_err(|_| "missing".to_string())?;
    if !st.is_file() {
        return Err("not a file".into());
    }
    let dir = Path::new(&s(cfg, "dataDir")).join("thumbs");
    let out = dir.join(format!("{}.png", thumb_key(file, &st)));
    if out.exists() {
        let now = std::time::SystemTime::now();
        if let Ok(f) = std::fs::File::options().write(true).open(&out) {
            let _ = f.set_times(std::fs::FileTimes::new().set_accessed(now).set_modified(now));
        }
        return Ok(out);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = js::ps(file);
    let part = PathBuf::from(format!("{}.part", js::ps(&out)));
    if thumb_picture(&name) {
        return Err("no image code here (Bob's window makes them)".into());
    }
    if !thumb_clip(&name) {
        return Err("not a picture or clip".into());
    }
    let Some(ff) = find_ffmpeg(cfg, &b.machine) else { return Err("no FFmpeg for clips".into()) };
    let size = THUMB_SIZE.to_string();
    let args: Vec<String> = ["-y", "-v", "error", "-ss", "1", "-i", &name, "-frames:v", "1", "-vf", &format!("scale={size}:{size}:force_original_aspect_ratio=decrease"), "-f", "image2", "-c:v", "png", &js::ps(&part)].iter().map(|x| x.to_string()).collect();
    let ff = js::ps(&ff);
    if b.outside.run(&ff, &args, std::time::Duration::from_secs(20)).is_none() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Command failed: {ff} {}", args.join(" ")));
    }
    if !part.exists() {
        return Err("FFmpeg made nothing".into());
    }
    if let Err(e) = std::fs::rename(&part, &out) {
        let _ = std::fs::remove_file(&part);
        return Err(e.to_string());
    }
    tidy_thumbs(&dir, THUMB_KEEP);
    Ok(out)
}

/// GET /api/thumb?path=: a small picture for the chest and Made by Bob, kept for a day by the browser. 404 means "show
/// the file itself or the kind's icon". Same rules as /api/file, and over the home network also what is on the Made list.
pub fn get_thumb(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let d = match describe(b, &cfg, &json!(c.q("path").unwrap_or(""))) {
        Ok(d) => d,
        Err(e) => return Reply::err(500, &e),
    };
    let path = d["path"].as_str().unwrap_or("").to_string();
    if d["ok"] != true || d["kind"] == "folder" || !can_thumb(d["name"].as_str().unwrap_or("")) {
        return Reply::err(404, "not found");
    }
    if !c.local && !in_inn(&cfg, &path) {
        match made_entry(&cfg, &path) {
            Ok(Some(_)) => {}
            Ok(None) => return Reply::err(404, "not found"),
            Err(e) => return Reply::err(500, &e),
        }
    }
    match thumb_for(b, &cfg, Path::new(&path)) {
        Ok(f) => serve_file(&dirname(&js::ps(&f)), &basename(&js::ps(&f)), &[("cache-control", "private, max-age=86400")]),
        Err(why) => Reply::err(404, &why),
    }
}

// ---------------------------------------------------------------- Made by Bob (made.js)

/// made.js kindOf: the Made by Bob kind of a described file.
fn kind_of(d: &Value) -> Value {
    if d["ok"] != true {
        return json!("file");
    }
    let name = d["name"].as_str().unwrap_or("").to_lowercase();
    let ext = extname(&name);
    match d["kind"].as_str() {
        Some("text") => json!("document"),
        Some("file") if [".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".odt", ".ods", ".odp", ".rtf"].contains(&ext.as_str()) => json!("document"),
        Some("file") if [".stl", ".obj", ".glb"].contains(&ext.as_str()) => json!("model"),
        _ => d["kind"].clone(),
    }
}

fn mtime_ms(p: &Path) -> Option<f64> {
    let st = std::fs::metadata(p).ok()?;
    Some(st.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64() * 1000.0)
}

/// Made.list: what Bob made, newest first (made.json, then pictures and clips in his own painter folder), kept to the
/// files he may still show. Err is the 500 Node answers with for an entry it can't read the path of.
pub fn made_list(b: &Brain, cfg: &Value, kind: &str, q: &str, limit: f64) -> Result<Vec<Value>, String> {
    let load = match js::read_json_strict(&Path::new(&s(cfg, "dataDir")).join("made.json")) {
        Some(Value::Array(a)) => a,
        _ => vec![],
    };
    let key = |p: &str| js::ps(&js::resolve(Path::new(p))).to_lowercase();
    let mut seen: Vec<String> = vec![];
    let mut rows: Vec<Value> = vec![];
    for x in load {
        let p = match x.get("path") {
            Some(Value::String(p)) => p.clone(),
            None => return Err("The \"paths[0]\" argument must be of type string. Received undefined".into()),
            Some(_) if x.is_object() => return Err("The \"paths[0]\" argument must be of type string.".into()),
            Some(_) => return Err("Cannot read properties of null (reading 'path')".into()),
        };
        let k = key(&p);
        if seen.contains(&k) {
            continue;
        }
        seen.push(k);
        rows.push(x);
    }
    let own = [s(cfg, "defaultPainterDir"), s(cfg, "painterDir")].into_iter().find(|d| !d.is_empty()).unwrap_or_default();
    if let Ok(rd) = std::fs::read_dir(&own) {
        let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        let media = [".png", ".jpg", ".jpeg", ".webp", ".gif", ".mp4", ".webm", ".mov", ".wav", ".mp3", ".ogg", ".flac", ".m4a", ".stl", ".glb"];
        for n in names {
            let low = n.to_lowercase();
            if !media.iter().any(|e| low.ends_with(e)) {
                continue;
            }
            let p = js::ps(&Path::new(&own).join(&n));
            let k = key(&p);
            if seen.contains(&k) {
                continue;
            }
            seen.push(k);
            let Some(at) = mtime_ms(Path::new(&p)) else { continue };
            rows.push(json!({ "path": p, "at": at, "tool": "painter" }));
        }
    }
    crate::games::js_sort(&mut rows, |a, b| js::number(b.get("at")) - js::number(a.get("at")));
    let words: Vec<String> = q.to_lowercase().split(js::is_js_space).filter(|w| !w.is_empty()).map(str::to_string).collect();
    let mut out = vec![];
    for x in rows {
        if out.len() as f64 >= limit {
            break;
        }
        let p = x["path"].as_str().unwrap_or("").to_string();
        let base = basename(&p).to_lowercase();
        if !words.is_empty() && !words.iter().all(|w| base.contains(w.as_str())) {
            continue;
        }
        if !allowed_file(b, cfg, &js::resolve(Path::new(&p))) {
            continue;
        }
        let d = describe(b, cfg, &json!(p))?;
        if d["ok"] != true {
            continue;
        }
        let mut v = Map::new();
        v.insert("type".into(), json!("file"));
        v.insert("kind".into(), kind_of(&d));
        for k in ["name", "path", "url", "bytes", "canOpen"] {
            v.insert(k.into(), d[k].clone());
        }
        if let Some(at) = x.get("at") {
            v.insert("at".into(), at.clone());
        }
        v.insert("tool".into(), if truthy(x.get("tool")) { x["tool"].clone() } else { json!("") });
        if let Some(title) = x.get("song").and_then(|s| s.get("title")).filter(|t| truthy(Some(t))) {
            v.insert("title".into(), title.clone());
            if let Some(sound) = x["song"].get("sound") {
                v.insert("sound".into(), sound.clone());
            }
        }
        // 3D models made in Blender: by smooth blend or as a mesh (agent/blender.rs).
        let way = crate::agent::blender::way_of(cfg, Path::new(&p));
        if let Some(w) = way {
            v.insert("way".into(), json!(w));
        }
        if if kind == "blend" || kind == "mesh" { way != Some(kind) } else { !kind.is_empty() && v["kind"] != kind } {
            continue;
        }
        out.push(Value::Object(v));
    }
    Ok(out)
}

/// GET /api/made?kind=&q=&limit=: the Made by Bob list. Over the home network, only what the door would hand out (the
/// inn folder, or a Made by Bob file in a save folder), without paths.
pub fn get_made(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let n = js::str_number(c.q("limit").unwrap_or(""));
    let limit = 200f64.min(if n == 0.0 || n.is_nan() { 60.0 } else { n });
    let list = match made_list(b, &cfg, c.q("kind").unwrap_or(""), c.q("q").unwrap_or(""), limit) {
        Ok(l) => l,
        Err(e) if e.starts_with("not ported yet") => return Reply::err(501, &e),
        Err(e) => return Reply::err(500, &e),
    };
    if c.local {
        return Reply::ok(json!(list));
    }
    let servable = |p: &str| js::resolve(&find_output(&cfg, &b.machine, &basename(p))) == js::resolve(Path::new(p));
    let out: Vec<Value> = list
        .into_iter()
        .filter(|x| x["path"].as_str().is_some_and(|p| !p.is_empty() && (in_inn(&cfg, p) || servable(p))))
        .map(|mut x| {
            x.as_object_mut().map(|o| o.remove("path"));
            x
        })
        .collect();
    Reply::ok(json!(out))
}

// ---------------------------------------------------------------- Bob's home folder (home.js)

/// home.js folderBytes: the bytes under a folder, links skipped, at most `budget` entries looked at.
pub(crate) fn folder_bytes(dir: &Path, budget: usize) -> (u64, bool) {
    fn walk(d: &Path, budget: usize, seen: &mut usize, bytes: &mut u64, partial: &mut bool) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut ents: Vec<std::fs::DirEntry> = rd.filter_map(|e| e.ok()).collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            *seen += 1;
            if *seen > budget {
                *partial = true;
                return;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                walk(&e.path(), budget, seen, bytes, partial);
            } else if let Ok(md) = std::fs::metadata(e.path()) {
                *bytes += md.len();
            }
        }
    }
    let (mut seen, mut bytes, mut partial) = (0, 0, false);
    walk(dir, budget, &mut seen, &mut bytes, &mut partial);
    (bytes, partial)
}

/// home.js gbText.
fn gb_text(bytes: u64) -> String {
    if bytes == 0 {
        return "0 MB".into();
    }
    let g = bytes as f64 / 1e9;
    if g >= 10.0 {
        format!("{} GB", js::num_text(js::round(g)))
    } else if g >= 1.0 {
        format!("{} GB", crate::everyday::to_fixed(g, 1))
    } else {
        format!("{} MB", js::num_text(1f64.max(js::round(bytes as f64 / 1e6))))
    }
}

/// os.tmpdir() for the `Machine`: TMPDIR, TMP or TEMP (TEMP or TMP on Windows), else the system's own, without a
/// trailing slash.
pub(crate) fn tmp_dir(m: &Machine) -> String {
    let pick = |keys: &[&str]| keys.iter().filter_map(|k| m.env(k)).find(|v| !v.is_empty()).map(str::to_string);
    if m.os() == "win" {
        let t = pick(&["TEMP", "TMP"]).unwrap_or_else(|| format!("{}\\temp", pick(&["SystemRoot", "windir"]).unwrap_or_else(|| "C:\\Windows".into())));
        if t.len() > 1 && t.ends_with('\\') && !t.ends_with(":\\") {
            return t[..t.len() - 1].to_string();
        }
        t
    } else {
        let t = pick(&["TMPDIR", "TMP", "TEMP"]).unwrap_or_else(|| "/tmp".into());
        if t.len() > 1 && t.ends_with('/') {
            return t[..t.len() - 1].to_string();
        }
        t
    }
}

/// home.js tempLike: a folder that clean-up tools empty, named, or ''.
pub(crate) fn temp_like(m: &Machine, dir: &str) -> &'static str {
    let d = js::ps(&js::resolve(Path::new(dir)));
    let d = d.trim_end_matches(['/', '\\']).to_string();
    let low = d.to_lowercase();
    let sep = std::path::MAIN_SEPARATOR;
    let under = |base: &str| {
        if base.is_empty() {
            return false;
        }
        let b = js::ps(&js::resolve(Path::new(base))).to_lowercase();
        low == b || low.starts_with(&format!("{b}{sep}"))
    };
    if under(&tmp_dir(m)) {
        return "a temporary folder";
    }
    let home = js::ps(&m.home_dir);
    let env = |k: &str| m.env(k).filter(|v| !v.is_empty()).map(str::to_string);
    match m.platform.as_str() {
        "win32" => {
            let local = env("LOCALAPPDATA").unwrap_or_else(|| js::ps(&m.home_dir.join("AppData").join("Local")));
            let roaming = env("APPDATA").unwrap_or_else(|| js::ps(&m.home_dir.join("AppData").join("Roaming")));
            if under(&local) || under(&roaming) || format!("{d}{sep}").to_lowercase().contains("\\appdata\\") {
                return "AppData";
            }
            let l = d.to_lowercase();
            if l.contains("\\windows\\") || l.ends_with("\\windows") {
                return "the Windows folder";
            }
        }
        "darwin" if under(&js::ps(&Path::new(&home).join("Library").join("Caches"))) => return "the Caches folder",
        "linux" if under(&env("XDG_CACHE_HOME").unwrap_or_else(|| js::ps(&Path::new(&home).join(".cache")))) => return "the cache folder",
        _ => {}
    }
    ""
}

/// home.js synced: the cloud service a folder syncs with, by its name, or ''.
pub(crate) fn synced(dir: &str) -> &'static str {
    let l = dir.to_lowercase();
    let word = |w: &str, text: &str| text.match_indices(w).any(|(i, _)| {
        // JavaScript's \b without the u flag: only ASCII letters, digits and _ make a word.
        let before = text[..i].chars().last().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        let after = text[i + w.len()..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        before && after
    });
    if l.contains("onedrive") {
        "OneDrive"
    } else if l.contains("dropbox") {
        "Dropbox"
    } else if l.contains("mobile documents") || l.contains("icloud") {
        "iCloud"
    } else if l.contains("google drive") || l.contains("googledrive") || l.contains("my drive") {
        "Google Drive"
    } else if word("box", &l) || word("boxsync", &l) {
        "Box"
    } else if l.contains("pcloud") {
        "pCloud"
    } else if l.contains("nextcloud") || l.contains("owncloud") {
        "Nextcloud"
    } else if l.contains("proton drive") || l.contains("protondrive") {
        "Proton Drive"
    } else if word("mega", &l) || word("megasync", &l) {
        "MEGA"
    } else if dir.contains("sync.com") || word("Sync", dir) {
        "Sync.com"
    } else if word("idrive", &l) {
        "IDrive"
    } else {
        ""
    }
}

/// home.js cloudWarning, in Bob's voice.
fn cloud_warning(name: &str, suggested: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    format!("This is a {name} folder, synced to the cloud. Bob recommends against it: every model (tens of GB) would be uploaded, and a sync pause or re-download can break a model while Bob is using it. A plain folder on this replicant matrix is better, like {suggested}.")
}

/// GET /api/home: home.js homeView. canMove is whether Bob's own window can move the home (Electron): false here.
pub fn get_home(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only on this replicant matrix itself.");
    }
    let cfg = b.cfg();
    let dir = s(&cfg, "agentDir");
    let root = Path::new(&dir);
    let (models, partial) = folder_bytes(&root.join("models"), 20000);
    let engines: u64 = ["llama.cpp", "sd.cpp", "whisper.cpp", "piper", "python", "audio-workshop"].iter().map(|f| folder_bytes(&root.join(f), 4000).0).sum();
    let suggested = b.machine.path_text(&b.machine.home_dir.join("Bob"));
    let cloud = synced(&dir);
    Reply::ok(json!({
        "folder": dir,
        "modelsBytes": models,
        "modelsText": format!("{}{}", gb_text(models), if partial { "+" } else { "" }),
        "enginesBytes": engines,
        "totalText": gb_text(models + engines),
        "tempLike": temp_like(&b.machine, &dir),
        "synced": cloud,
        "cloudWarning": cloud_warning(cloud, &suggested),
        "suggested": suggested,
        "canMove": false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_clouds_read_as_bob_says_them() {
        assert_eq!(gb_text(0), "0 MB");
        assert_eq!(gb_text(400_000), "1 MB");
        assert_eq!(gb_text(1_250_000_000), "1.3 GB");
        assert_eq!(gb_text(12_600_000_000), "13 GB");
        assert_eq!(synced("/home/me/Dropbox/Bob"), "Dropbox");
        assert_eq!(synced("/home/me/box/Bob"), "Box");
        assert_eq!(synced("/home/me/boxes/Bob"), "");
        assert_eq!(synced("/home/me/Sync/Bob"), "Sync.com");
        assert_eq!(synced("/home/me/sync/Bob"), "");
    }

    #[test]
    fn temporary_and_cache_folders_are_named() {
        let mut m = Machine::test();
        m.home_dir = PathBuf::from("/home/me");
        m.env.insert("TMPDIR".into(), "/var/tmp/".into());
        assert_eq!(temp_like(&m, "/var/tmp/Bob"), "a temporary folder");
        assert_eq!(temp_like(&m, "/home/me/.cache/Bob"), "the cache folder");
        assert_eq!(temp_like(&m, "/home/me/Bob"), "");
    }

    #[test]
    fn names_and_extensions_split_as_path_does() {
        assert_eq!(extname("/a/b.TXT"), ".TXT");
        assert_eq!(extname("/a/.bashrc"), "");
        assert_eq!(basename("/a/b/"), "b");
        assert_eq!(encode_uri_component("/a b/ü"), "%2Fa%20b%2F%C3%BC");
        assert_eq!(decode_uri_component("a%20b"), Some("a b".into()));
        assert_eq!(decode_uri_component("%zz"), None);
    }
}
