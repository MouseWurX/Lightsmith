// The locked sandbox the tools the Maker made and the tools from tool packs run in (Bob's selftools.js runSandboxed,
// sandboxHolds, netGuard; selftools-runner.mjs).
//
// A tool is plain JavaScript written for Node's built-in modules. Lightsmith runs it in its own embedded JavaScript
// engine (QuickJS, through rquickjs), not in Node, so nothing has to be installed. The engine starts with no way to
// reach the computer at all; the only ways out are the few native calls below, and each checks the tool's card:
// it can read its own folder and the folders on its card, write its work folder and the folders on its card, and
// nothing else. It can't start programs, load other code, or reach the internet unless the card said yes (then only
// through fetch). It gets no keys and no environment, a time limit, a memory cap and its own thread.
//
// data/jsbox/core.js rebuilds the parts of Node a tool uses (fs, fs/promises, path, url, crypto, zlib, util, buffer,
// events, os, querystring, assert, timers, string_decoder, and the globals console, Buffer, URL, TextEncoder,
// setTimeout, fetch...) on those calls, so tools made for Bob's Node sandbox keep working unchanged.
//
// Difference from Bob: Bob ran the tool in Node with its permission switch on (Electron as Node). Lightsmith needs no
// Node: a tool that imports a part this runner doesn't have (stream, readline, http...) is told so by name.

use crate::config::Machine;
use crate::js;
use rquickjs::loader::{BuiltinLoader, BuiltinResolver};
use rquickjs::{CatchResultExt, Context, Ctx, Function, Module, Object, Promise, Runtime, TypedArray, Value as JsValue};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// The runner's own built-in parts, as a script run before the tool.
pub const CORE: &str = include_str!("../../data/jsbox/core.js");

/// The modules a tool may import (bare or with "node:" in front). Everything else is refused by name.
pub const MODULES: &[&str] = &["fs", "fs/promises", "path", "path/posix", "path/win32", "url", "crypto", "zlib", "util", "buffer", "events", "os", "querystring", "assert", "assert/strict", "timers", "timers/promises", "string_decoder"];

/// The most a tool's engine may hold (Node's --max-old-space-size=512 in Bob's sandbox).
const MEMORY: usize = 512 * 1024 * 1024;
/// The most one file read or one download may be.
const MAX_READ: u64 = 256 * 1024 * 1024;
const MAX_FETCH: usize = 50 * 1024 * 1024;

/// The tool runner: built into the app, so it is always there. `net`: it can let a tool reach the internet for one
/// run only (netGuard), which it always can, since fetch is its own.
#[derive(Debug, Clone)]
pub struct Engine {
    pub net: bool,
}

/// What the probe found (sandboxHolds): { ok, net } or { ok: false, why }.
#[derive(Debug, Clone)]
pub struct Holds {
    pub ok: bool,
    pub net: bool,
    pub why: String,
}

/// The tool runner. Never fails: it is part of the app (Bob's `node()` failed when Node.js wasn't installed).
pub fn engine(_m: &Machine) -> Result<Engine, String> {
    Ok(Engine { net: true })
}

/// What one run gave: { ok, out } or { ok: false, error, blocked }, with the last of its output and whether it ran out
/// of time.
#[derive(Debug, Clone, Default)]
pub struct Ran {
    pub ok: bool,
    pub out: String,
    pub error: String,
    pub blocked: bool,
    pub timed_out: bool,
    pub log: String,
}

/// One run's settings.
pub struct Job<'a> {
    pub dir: &'a Path,
    /// The code file inside dir ("tool.mjs" for a made tool; a pack names its own).
    pub file: &'a str,
    pub input: &'a Value,
    pub reads: &'a [String],
    pub writes: &'a [String],
    pub internet: bool,
    pub timeout_sec: u64,
}

/// The folders one run may touch, as real paths, and what it has said so far.
struct Room {
    reads: Vec<PathBuf>,
    writes: Vec<PathBuf>,
    internet: bool,
    log: Mutex<String>,
    stop: Arc<AtomicBool>,
    deadline: Instant,
}

/// A path the tool named, as the real path it means (relative ones from its work folder).
fn real_of(p: &str, work: &Path) -> PathBuf {
    let p = Path::new(p);
    let full = if js::is_abs(&js::ps(p)) { p.to_path_buf() } else { work.join(p) };
    js::real(&js::resolve(&full))
}

fn inside(p: &Path, root: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        let low = |x: &Path| PathBuf::from(js::ps(x).to_lowercase());
        low(p).starts_with(low(root))
    } else {
        p.starts_with(root)
    }
}

impl Room {
    fn may_read(&self, p: &Path) -> bool {
        self.reads.iter().chain(self.writes.iter()).any(|r| inside(p, r))
    }
    fn may_write(&self, p: &Path) -> bool {
        self.writes.iter().any(|r| inside(p, r))
    }
    fn say(&self, s: &str) {
        let mut l = self.log.lock().unwrap();
        l.push_str(s);
        if l.len() > 40_000 {
            let cut = l.len() - 20_000;
            let cut = (cut..l.len()).find(|i| l.is_char_boundary(*i)).unwrap_or(cut);
            l.drain(..cut);
        }
    }
    fn over(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || Instant::now() > self.deadline
    }
}

fn platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        a => a,
    }
}

// ---------------------------------------------------------------- the native calls

type R<'js> = rquickjs::Result<JsValue<'js>>;

/// The failure object core.js turns into an Error with Node's code: { __err, message, path, write }.
fn err<'js>(ctx: &Ctx<'js>, code: &str, message: &str, path: &Path, write: bool) -> R<'js> {
    let o = Object::new(ctx.clone())?;
    o.set("__err", code)?;
    o.set("message", message)?;
    o.set("path", js::ps(path))?;
    o.set("write", write)?;
    Ok(o.into_value())
}

fn denied<'js>(ctx: &Ctx<'js>, p: &Path, write: bool) -> R<'js> {
    err(ctx, "ERR_ACCESS_DENIED", "Access to this API has been restricted", p, write)
}

fn io<'js>(ctx: &Ctx<'js>, e: &std::io::Error, p: &Path) -> R<'js> {
    use std::io::ErrorKind as K;
    let code = match e.kind() {
        K::NotFound => "ENOENT",
        K::AlreadyExists => "EEXIST",
        K::PermissionDenied => "EACCES",
        K::DirectoryNotEmpty => "ENOTEMPTY",
        K::NotADirectory => "ENOTDIR",
        K::IsADirectory => "EISDIR",
        _ => "EIO",
    };
    err(ctx, code, &e.to_string(), p, false)
}

fn bytes<'js>(ctx: &Ctx<'js>, b: Vec<u8>) -> R<'js> {
    Ok(TypedArray::<u8>::new(ctx.clone(), b)?.into_value())
}

fn arg_bytes(v: &JsValue) -> Vec<u8> {
    // SAFETY: the bytes are copied out at once, before any JavaScript runs again.
    v.as_object().and_then(|o| o.as_typed_array::<u8>()).and_then(|t| unsafe { t.as_bytes() }.map(<[u8]>::to_vec)).unwrap_or_default()
}

fn ms(t: std::io::Result<std::time::SystemTime>) -> f64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).map(|m| m.floor()).unwrap_or(0.0)
}

fn mode(md: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        md.mode()
    }
    #[cfg(not(unix))]
    {
        if md.is_dir() {
            0o40666
        } else {
            0o100666
        }
    }
}

fn hex_bytes(h: &str) -> Vec<u8> {
    (0..h.len() / 2).filter_map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()).collect()
}

/// zlib's gzip, gunzip, deflate, inflate, deflateRaw, inflateRaw and unzip.
fn zip(kind: &str, data: &[u8], level: i32) -> Result<Vec<u8>, String> {
    use miniz_oxide::{deflate, inflate};
    let level = if (0..=9).contains(&level) { level as u8 } else { 6 };
    let limit = MAX_READ as usize;
    let bad = |_| "incorrect header check".to_string();
    match kind {
        "deflateRaw" => Ok(deflate::compress_to_vec(data, level)),
        "deflate" => Ok(deflate::compress_to_vec_zlib(data, level)),
        "gzip" => {
            let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, if cfg!(windows) { 10 } else { 3 }];
            out.extend(deflate::compress_to_vec(data, level));
            out.extend(crate::zip::crc32(data).to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            Ok(out)
        }
        "inflateRaw" => inflate::decompress_to_vec_with_limit(data, limit).map_err(bad),
        "inflate" => inflate::decompress_to_vec_zlib_with_limit(data, limit).map_err(bad),
        "gunzip" | "unzip" if data.starts_with(&[0x1f, 0x8b]) => {
            if data.len() < 18 || data[2] != 8 {
                return Err("incorrect header check".into());
            }
            let flags = data[3];
            let mut at = 10usize;
            if flags & 4 != 0 {
                let n = u16::from_le_bytes([*data.get(at).unwrap_or(&0), *data.get(at + 1).unwrap_or(&0)]) as usize;
                at += 2 + n;
            }
            for bit in [8u8, 16] {
                if flags & bit != 0 {
                    while at < data.len() && data[at] != 0 {
                        at += 1;
                    }
                    at += 1;
                }
            }
            if flags & 2 != 0 {
                at += 2;
            }
            if at >= data.len() {
                return Err("unexpected end of file".into());
            }
            inflate::decompress_to_vec_with_limit(&data[at..], limit).map_err(bad)
        }
        "unzip" => inflate::decompress_to_vec_zlib_with_limit(data, limit).map_err(bad),
        "gunzip" => Err("incorrect header check".into()),
        _ => Err(format!("unknown zlib call {kind}")),
    }
}

/// fetch: one request through the computer's curl, redirects followed (up to 5), the body up to 50 MB. Stops when the
/// run is stopped or out of time, or after `wait_ms` when the tool asked for a limit (AbortSignal.timeout).
fn fetch(room: &Room, method: &str, url: &str, headers: &[(String, String)], body: &[u8], wait_ms: u64) -> Result<(Value, Vec<u8>), String> {
    use crate::outside::Fetch;
    let (mut method, mut url, mut body) = (method.to_string(), url.to_string(), body.to_vec());
    let mut redirected = false;
    for _ in 0..=5 {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(format!("only http and https addresses can be fetched ({url})"));
        }
        let cut = crate::outside::Cut::new();
        let done = Arc::new(AtomicBool::new(false));
        let started = Instant::now();
        let watch = {
            let (cut, done, stop, deadline) = (cut.clone(), done.clone(), room.stop.clone(), room.deadline);
            std::thread::spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    if stop.load(Ordering::SeqCst) || Instant::now() > deadline || (wait_ms > 0 && started.elapsed() > Duration::from_millis(wait_ms)) {
                        cut.cut();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
        };
        let res = crate::outside::Curl.send_web(&method, &url, headers, &body, &cut).and_then(|mut o| {
            let mut got = Vec::new();
            (&mut o.body).take(MAX_FETCH as u64 + 1).read_to_end(&mut got).map_err(|e| e.to_string())?;
            if got.len() > MAX_FETCH {
                return Err("the answer is bigger than 50 MB".into());
            }
            Ok((o.status, o.headers, got))
        });
        done.store(true, Ordering::SeqCst);
        let _ = watch.join();
        let (status, got_headers, got) = res.map_err(|e| if cut.is_cut() { "the request was stopped".to_string() } else { e })?;
        let location = got_headers.iter().rev().find(|(k, _)| k == "location").map(|(_, v)| v.clone());
        if let (true, Some(loc)) = (matches!(status, 301 | 302 | 303 | 307 | 308), location) {
            url = super::web::Url::parse(&url).and_then(|base| super::web::Url::join(&loc, &base)).map(|u| u.href()).ok_or("a bad redirect")?;
            if status == 303 || ((status == 301 || status == 302) && method == "POST") {
                method = "GET".into();
                body.clear();
            }
            redirected = true;
            continue;
        }
        let meta = json!({ "status": status, "statusText": "", "url": url, "redirected": redirected, "headers": got_headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>() });
        return Ok((meta, got));
    }
    Err("too many redirects".into())
}

/// The native calls core.js builds Node's parts on, as `__ls`.
fn install<'js>(ctx: &Ctx<'js>, room: Rc<Room>, work: PathBuf) -> rquickjs::Result<()> {
    let ls = Object::new(ctx.clone())?;
    ls.set("platform", platform())?;
    ls.set("arch", arch())?;
    ls.set("internet", room.internet)?;
    macro_rules! native {
        ($name:literal, |$c:ident, $r:ident, $w:ident $(, $a:ident : $t:ty)*| $body:expr) => {{
            let room = room.clone();
            let work = work.clone();
            ls.set($name, Function::new(ctx.clone(), move |$c: Ctx<'js> $(, $a: $t)*| -> R<'js> {
                #[allow(unused_variables)]
                let ($r, $w) = (&room, &work);
                $body
            })?)?;
        }};
    }
    native!("log", |c, _room, _work, s: String| {
        _room.say(&s);
        Ok(JsValue::new_undefined(c))
    });
    native!("enc", |c, _room, _work, s: String| bytes(&c, s.into_bytes()));
    native!("dec", |c, _room, _work, b: JsValue<'js>| rquickjs::String::from_str(c, &String::from_utf8_lossy(&arg_bytes(&b))).map(|s| s.into_value()));
    native!("random", |c, _room, _work, n: f64| bytes(&c, super::live::random_bytes(n.clamp(0.0, 65536.0) as usize)));
    native!("hash", |c, _room, _work, alg: String, b: JsValue<'js>| {
        let data = arg_bytes(&b);
        let out = match alg.as_str() {
            "sha256" => crate::hash::sha256(&data).to_vec(),
            "sha1" => hex_bytes(&crate::hash::sha1_hex(&data)),
            _ => hex_bytes(&crate::hash::md5_hex(&data)),
        };
        bytes(&c, out)
    });
    native!("zip", |c, _room, _work, kind: String, b: JsValue<'js>, level: f64| match zip(&kind, &arg_bytes(&b), level as i32) {
        Ok(v) => bytes(&c, v),
        Err(e) => err(&c, "Z_DATA_ERROR", &e, Path::new(""), false),
    });
    native!("read", |c, _room, _work, p: String| {
        let f = real_of(&p, _work);
        if !_room.may_read(&f) {
            return denied(&c, &f, false);
        }
        match std::fs::metadata(&f) {
            Ok(m) if m.is_dir() => return err(&c, "EISDIR", "illegal operation on a directory", &f, false),
            Ok(m) if m.len() > MAX_READ => return err(&c, "ERR_FS_FILE_TOO_LARGE", "The file is bigger than 256 MB, too big for a tool to read whole.", &f, false),
            _ => {}
        }
        match std::fs::read(&f) {
            Ok(b) => bytes(&c, b),
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("write", |c, _room, _work, p: String, b: JsValue<'js>, append: bool, excl: bool| {
        let f = real_of(&p, _work);
        if !_room.may_write(&f) {
            return denied(&c, &f, true);
        }
        let data = arg_bytes(&b);
        let r = std::fs::OpenOptions::new().write(true).create(!excl).create_new(excl).append(append).truncate(!append).open(&f).and_then(|mut h| std::io::Write::write_all(&mut h, &data));
        match r {
            Ok(()) => Ok(JsValue::new_undefined(c)),
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("exists", |c, _room, _work, p: String| {
        let f = real_of(&p, _work);
        Ok(JsValue::new_bool(c, _room.may_read(&f) && f.exists()))
    });
    native!("access", |c, _room, _work, p: String, write: bool| {
        let f = real_of(&p, _work);
        if !(if write { _room.may_write(&f) } else { _room.may_read(&f) }) {
            return denied(&c, &f, write);
        }
        match std::fs::metadata(&f) {
            Ok(_) => Ok(JsValue::new_undefined(c)),
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("stat", |c, _room, _work, p: String, link: bool| {
        let given = js::resolve(&if js::is_abs(&p) { PathBuf::from(&p) } else { _work.join(&p) });
        let f = real_of(&p, _work);
        if !_room.may_read(&f) {
            return denied(&c, &f, false);
        }
        let md = if link { std::fs::symlink_metadata(&given) } else { std::fs::metadata(&f) };
        match md {
            Ok(m) => {
                let s = json!({ "size": m.len(), "mode": mode(&m), "mtimeMs": ms(m.modified()), "atimeMs": ms(m.accessed()), "ctimeMs": ms(m.modified()), "birthtimeMs": ms(m.created()), "file": m.is_file(), "dir": m.is_dir(), "link": m.file_type().is_symlink() });
                rquickjs::String::from_str(c, &s.to_string()).map(|s| s.into_value())
            }
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("readdir", |c, _room, _work, p: String, deep: bool| {
        let f = real_of(&p, _work);
        if !_room.may_read(&f) {
            return denied(&c, &f, false);
        }
        let mut out: Vec<Value> = Vec::new();
        let mut todo = vec![(f.clone(), String::new())];
        let sep = std::path::MAIN_SEPARATOR.to_string();
        let mut first = true;
        while let Some((dir, pre)) = todo.pop() {
            let rd = match std::fs::read_dir(&dir) {
                Ok(r) => r,
                Err(e) if first => return io(&c, &e, &f),
                Err(_) => continue,
            };
            first = false;
            let mut names: Vec<(String, &str)> = Vec::new();
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let kind = match e.file_type() {
                    Ok(t) if t.is_symlink() => "link",
                    Ok(t) if t.is_dir() => "dir",
                    Ok(_) => "file",
                    Err(_) => "file",
                };
                names.push((name, kind));
            }
            names.sort();
            for (name, kind) in names {
                let rel = if pre.is_empty() { name.clone() } else { format!("{pre}{sep}{name}") };
                if deep && kind == "dir" {
                    todo.push((dir.join(&name), rel.clone()));
                }
                out.push(json!([rel, kind]));
            }
        }
        rquickjs::String::from_str(c, &Value::Array(out).to_string()).map(|s| s.into_value())
    });
    native!("mkdir", |c, _room, _work, p: String, deep: bool| {
        let f = real_of(&p, _work);
        if !_room.may_write(&f) {
            return denied(&c, &f, true);
        }
        if deep {
            let mut first = None;
            let mut d = f.as_path();
            while !d.exists() {
                first = Some(d.to_path_buf());
                match d.parent() {
                    Some(up) => d = up,
                    None => break,
                }
            }
            return match std::fs::create_dir_all(&f) {
                Ok(()) => match first {
                    Some(x) => rquickjs::String::from_str(c, &js::ps(&x)).map(|s| s.into_value()),
                    None => Ok(JsValue::new_undefined(c)),
                },
                Err(e) => io(&c, &e, &f),
            };
        }
        match std::fs::create_dir(&f) {
            Ok(()) => Ok(JsValue::new_undefined(c)),
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("rm", |c, _room, _work, p: String, deep: bool, force: bool, dir_only: bool| {
        let f = real_of(&p, _work);
        if !_room.may_write(&f) {
            return denied(&c, &f, true);
        }
        let md = match std::fs::symlink_metadata(&f) {
            Ok(m) => m,
            Err(_) if force => return Ok(JsValue::new_undefined(c)),
            Err(e) => return io(&c, &e, &f),
        };
        let r = if md.is_dir() {
            if deep {
                std::fs::remove_dir_all(&f)
            } else if dir_only {
                std::fs::remove_dir(&f)
            } else {
                return err(&c, "ERR_FS_EISDIR", &format!("Path is a directory: {}", js::ps(&f)), &f, false);
            }
        } else if dir_only {
            return err(&c, "ENOTDIR", "not a directory", &f, false);
        } else {
            std::fs::remove_file(&f)
        };
        match r {
            Ok(()) => Ok(JsValue::new_undefined(c)),
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("rename", |c, _room, _work, a: String, b: String| {
        let (f, t) = (real_of(&a, _work), real_of(&b, _work));
        for x in [&f, &t] {
            if !_room.may_write(x) {
                return denied(&c, x, true);
            }
        }
        match std::fs::rename(&f, &t) {
            Ok(()) => Ok(JsValue::new_undefined(c)),
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("copy", |c, _room, _work, a: String, b: String, excl: bool, deep: bool| {
        let (f, t) = (real_of(&a, _work), real_of(&b, _work));
        if !_room.may_read(&f) {
            return denied(&c, &f, false);
        }
        if !_room.may_write(&t) {
            return denied(&c, &t, true);
        }
        if excl && t.exists() {
            return err(&c, "EEXIST", "file already exists", &t, false);
        }
        fn copy_all(f: &Path, t: &Path, deep: bool) -> std::io::Result<()> {
            if f.is_dir() {
                if !deep {
                    return Err(std::io::Error::new(std::io::ErrorKind::IsADirectory, "is a directory"));
                }
                std::fs::create_dir_all(t)?;
                for e in std::fs::read_dir(f)?.flatten() {
                    if e.file_type().is_ok_and(|x| x.is_symlink()) {
                        continue;
                    }
                    copy_all(&e.path(), &t.join(e.file_name()), deep)?;
                }
                Ok(())
            } else {
                std::fs::copy(f, t).map(|_| ())
            }
        }
        match copy_all(&f, &t, deep) {
            Ok(()) => Ok(JsValue::new_undefined(c)),
            Err(e) => io(&c, &e, &f),
        }
    });
    native!("realpath", |c, _room, _work, p: String| {
        let f = real_of(&p, _work);
        if !_room.may_read(&f) {
            return denied(&c, &f, false);
        }
        if !f.exists() {
            return err(&c, "ENOENT", "no such file or directory", &f, false);
        }
        rquickjs::String::from_str(c, &js::ps(&f)).map(|s| s.into_value())
    });
    native!("fetch", |c, _room, _work, method: String, url: String, headers: String, body: JsValue<'js>, wait: f64| {
        if !_room.internet {
            return err(&c, "ERR_NO_INTERNET", "This tool's card doesn't allow the internet.", Path::new(""), false);
        }
        let hs: Vec<(String, String)> = serde_json::from_str::<Vec<(String, String)>>(&headers).unwrap_or_default();
        match fetch(_room, &method, &url, &hs, &arg_bytes(&body), if wait > 0.0 { wait as u64 } else { 0 }) {
            Ok((meta, got)) => {
                let o = Object::new(c.clone())?;
                o.set("meta", meta.to_string())?;
                o.set("body", TypedArray::<u8>::new(c.clone(), got)?)?;
                Ok(o.into_value())
            }
            Err(e) => err(&c, "ERR_FETCH", &e, Path::new(""), false),
        }
    });
    ctx.globals().set("__ls", ls)?;
    Ok(())
}

/// Each allowed module as an ES module over core.js's `__lsMods`: its default export and every name it has.
fn module_source(ctx: &Ctx, name: &str) -> String {
    let keys: Vec<String> = ctx.eval::<Vec<String>, _>(format!("Object.keys(globalThis.__lsMods[{}])", serde_json::to_string(name).unwrap_or_default())).unwrap_or_default();
    let ok = |k: &String| {
        !k.is_empty() && k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$') && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') && !["default", "constructor"].contains(&k.as_str())
    };
    let names: Vec<&String> = keys.iter().filter(|k| ok(k)).collect();
    let mut s = format!("const M = globalThis.__lsMods[{}];\nexport default M;\n", serde_json::to_string(name).unwrap_or_default());
    if !names.is_empty() {
        s.push_str(&format!("export const {{ {} }} = M;\n", names.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")));
    }
    s
}

/// The error a JavaScript failure reads as: its message, without the engine's stack.
fn said(e: &rquickjs::CaughtError) -> String {
    let t = e.to_string();
    let t = t.trim();
    let first = t.split("\n    at ").next().unwrap_or(t).trim();
    first.strip_prefix("Error: ").unwrap_or(first).to_string()
}

/// A failure to load the tool, in plain words (a part this runner doesn't have is named).
fn load_failure(text: &str) -> String {
    if let Some(rest) = text.split("Error resolving module '").nth(1) {
        let name = rest.split('\'').next().unwrap_or("");
        let bare = name.strip_prefix("node:").unwrap_or(name);
        return format!("It uses \"{name}\", which the tool runner doesn't have. A tool can use {} (and fetch, when the card allows the internet). Make the tool again with those.", plain_list(bare));
    }
    text.to_string()
}

fn plain_list(_skip: &str) -> String {
    let core = ["fs", "path", "url", "crypto", "zlib", "util", "buffer", "events", "os", "querystring", "assert", "timers", "string_decoder"];
    core.join(", ")
}

/// The part of a run that happens on the engine's own thread.
fn run_here(room: Rc<Room>, code: String, input: String, work: PathBuf, files: PathBuf) -> Result<Value, String> {
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(MEMORY);
    rt.set_max_stack_size(4 * 1024 * 1024);
    {
        let room = room.clone();
        rt.set_interrupt_handler(Some(Box::new(move || room.over())));
    }
    let cx = Context::full(&rt).map_err(|e| e.to_string())?;
    // First the natives and core.js, then (outside the engine's lock) the modules over them, then the tool.
    let sources = cx.with(|ctx| -> Result<Vec<(String, String)>, String> {
        install(&ctx, room.clone(), work.clone()).map_err(|e| e.to_string())?;
        ctx.eval::<(), _>(CORE).catch(&ctx).map_err(|e| format!("The tool runner didn't start: {}", said(&e)))?;
        Ok(MODULES.iter().map(|m| (m.to_string(), module_source(&ctx, m))).collect())
    })?;
    let mut resolver = BuiltinResolver::default().with_module("tool");
    let mut loader = BuiltinLoader::default().with_module("tool", code);
    for (m, src) in sources {
        for name in [m.clone(), format!("node:{m}")] {
            resolver.add_module(name.clone());
            loader.add_module(name, src.clone());
        }
    }
    rt.set_loader(resolver, loader);
    cx.with(|ctx| -> Result<Value, String> {
        let gone = |room: &Room| if room.stop.load(Ordering::SeqCst) { "Stopped.".to_string() } else { "__timeout".to_string() };
        let ns: Object = match Module::import(&ctx, "tool").catch(&ctx).and_then(|p| p.finish::<Object>().catch(&ctx)) {
            Ok(ns) => ns,
            Err(_) if room.over() => return Err(gone(&room)),
            Err(e) => return Ok(json!({ "ok": false, "error": js::slice(&load_failure(&said(&e)), 2000) })),
        };
        let call: Function = ctx.globals().get("__lsCall").map_err(|e| e.to_string())?;
        let timers: Function = ctx.globals().get("__lsTimers").map_err(|e| e.to_string())?;
        let p: Promise = call.call((ns, input, js::ps(&work), js::ps(&files))).catch(&ctx).map_err(|e| if room.over() { gone(&room) } else { said(&e) })?;
        let mut idle = false;
        loop {
            let r: rquickjs::Result<String> = p.finish();
            match r {
                Err(rquickjs::Error::WouldBlock) => {}
                _ if room.over() => return Err(gone(&room)),
                r => {
                    return match r.catch(&ctx) {
                        Ok(s) => serde_json::from_str(&s).map_err(|e| e.to_string()),
                        Err(_) if room.over() => Err(gone(&room)),
                        Err(e) => Ok(json!({ "ok": false, "error": js::slice(&said(&e), 2000) })),
                    };
                }
            }
            if room.over() {
                return Err(gone(&room));
            }
            let next: f64 = timers.call(()).catch(&ctx).map_err(|e| if room.over() { gone(&room) } else { said(&e) })?;
            if next < 0.0 {
                // Nothing left to wait for: one more turn for what the last timers started, then it never will finish.
                if idle {
                    return Ok(json!({ "ok": false, "error": "It stopped without an answer (its run never finished, and nothing was left to wait for)." }));
                }
                idle = true;
                continue;
            }
            idle = false;
            // Sleep until the next timer, a little at a time so Stop and the time limit still work.
            let until = Instant::now() + Duration::from_millis(next as u64);
            while Instant::now() < until && !room.over() {
                std::thread::sleep(Duration::from_millis(10).min(until.saturating_duration_since(Instant::now())));
            }
        }
    })
}

/// runSandboxed. Never fails for the tool's own failure.
pub fn run(_m: &Machine, _engine: &Engine, job: &Job, stop: &AtomicBool) -> Ran {
    let fail = |why: String| Ran { ok: false, error: why, ..Default::default() };
    let dir = js::real(job.dir);
    let work = dir.join("work");
    if let Err(e) = std::fs::create_dir_all(&work) {
        return fail(format!("It couldn't start: {e}"));
    }
    let work = js::real(&work);
    let code_file = job.file.split('/').fold(dir.clone(), |p, part| p.join(part));
    let code = match std::fs::read_to_string(&code_file) {
        Ok(c) => c,
        Err(e) => return fail(format!("It couldn't start: {e}")),
    };
    let real_list = |l: &[String]| l.iter().map(|f| js::real(&js::resolve(Path::new(f)))).collect::<Vec<_>>();
    let mut reads = vec![dir.clone()];
    reads.extend(real_list(job.reads));
    let mut writes = vec![work.clone()];
    writes.extend(real_list(job.writes));
    // The stop flag is borrowed; the engine's thread watches its own, which this thread keeps in step.
    let stop_here = Arc::new(AtomicBool::new(false));
    let room = Room { reads, writes, internet: job.internet, log: Mutex::new(String::new()), stop: stop_here.clone(), deadline: Instant::now() + Duration::from_secs(job.timeout_sec.max(1)) };
    let input = if job.input.is_null() { "{}".to_string() } else { serde_json::to_string(job.input).unwrap_or_else(|_| "{}".into()) };
    let files = dir.join("files");
    let shared: Arc<Mutex<Option<(Result<Value, String>, String)>>> = Arc::new(Mutex::new(None));
    let handle = {
        let shared = shared.clone();
        let work = work.clone();
        // The Room holds no engine values, so it is built here and moved over whole.
        let room = Arc::new(Mutex::new(Some(room)));
        std::thread::Builder::new().name("tool-runner".into()).stack_size(16 * 1024 * 1024).spawn(move || {
            let room = Rc::new(room.lock().unwrap().take().expect("room"));
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_here(room.clone(), code, input, work, files)));
            let res = res.unwrap_or_else(|_| Err("The tool runner stopped unexpectedly.".into()));
            let log = room.log.lock().unwrap().clone();
            *shared.lock().unwrap() = Some((res, log));
        })
    };
    let handle = match handle {
        Ok(h) => h,
        Err(e) => return fail(format!("It couldn't start: {e}")),
    };
    while !handle.is_finished() {
        if stop.load(Ordering::SeqCst) {
            stop_here.store(true, Ordering::SeqCst);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = handle.join();
    let (res, log) = shared.lock().unwrap().take().unwrap_or((Err("It stopped without an answer.".into()), String::new()));
    let tail = |s: &str, n: usize| if s.len() > n { s[(s.len() - n..).find(|i| s.is_char_boundary(*i)).unwrap_or(s.len() - n)..].to_string() } else { s.to_string() };
    match res {
        Ok(a) => Ran { ok: a["ok"] == true, out: js::string_or_empty(a.get("out")), error: js::string_or_empty(a.get("error")), blocked: a["blocked"] == true, timed_out: false, log: tail(&log, 4000) },
        Err(e) if e == "__timeout" => Ran { ok: false, error: format!("It ran past its {}-second limit and was stopped.", job.timeout_sec), timed_out: true, log: tail(&log, 4000), ..Default::default() },
        Err(e) => Ran { ok: false, error: js::slice(&e, 600), log: tail(&log, 4000), ..Default::default() },
    }
}

/// sandboxHolds: does the sandbox really hold here? A tiny probe tries to read a file outside its folder and to load
/// the module that starts programs; both must be refused. Asked once while the app runs (`fresh` asks again).
static PROBED: Mutex<Option<Holds>> = Mutex::new(None);

/// What the last probe found, without probing (selftools.js `probed`, shown on the Tools page): None before any.
pub fn probed() -> Option<Holds> {
    PROBED.lock().unwrap().clone()
}

pub fn holds(m: &Machine, tools_dir: &Path, fresh: bool) -> Holds {
    if !fresh {
        if let Some(h) = PROBED.lock().unwrap().clone() {
            return h;
        }
    }
    let first = PROBED.lock().unwrap().is_none();
    if first {
        // One draft at a time: whatever a "Not now" left goes when the app starts.
        let _ = std::fs::remove_dir_all(tools_dir.join("_drafts"));
    }
    let h = probe(m, tools_dir);
    *PROBED.lock().unwrap() = Some(h.clone());
    h
}

fn probe(m: &Machine, tools_dir: &Path) -> Holds {
    let base = tools_dir.join("_probe");
    let dir = base.join("tool");
    let outside = base.join("outside.txt");
    let res = (|| -> Result<Ran, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(&outside, "outside").map_err(|e| e.to_string())?;
        let code = format!(
            "import fs from 'node:fs';\nexport async function run() {{\n  const r = {{}};\n  try {{ fs.readFileSync({}, 'utf8'); r.read = 'leaked'; }} catch (e) {{ r.read = e.code === 'ERR_ACCESS_DENIED' ? 'held' : 'other:' + e.code; }}\n  try {{ await import('node:child_process'); r.spawn = 'leaked'; }} catch (e) {{ r.spawn = 'held'; }}\n  return r;\n}}",
            serde_json::to_string(&js::ps(&js::real(&outside))).unwrap_or_default()
        );
        std::fs::write(dir.join("tool.mjs"), code).map_err(|e| e.to_string())?;
        let engine = engine(m)?;
        Ok(run(m, &engine, &Job { dir: &dir, file: "tool.mjs", input: &json!({}), reads: &[], writes: &[], internet: false, timeout_sec: 30 }, &AtomicBool::new(false)))
    })();
    let _ = std::fs::remove_dir_all(&base);
    match res {
        Err(why) => Holds { ok: false, net: false, why },
        Ok(r) => {
            let got: Value = serde_json::from_str(if r.out.is_empty() { "{}" } else { &r.out }).unwrap_or(json!({}));
            if got["read"] == "held" && got["spawn"] == "held" {
                Holds { ok: true, net: true, why: String::new() }
            } else if r.ok {
                Holds { ok: false, net: false, why: format!("the probe {}", if got["read"] != "held" { "could read a file outside its folder" } else { "could start a program" }) }
            } else {
                Holds { ok: false, net: false, why: format!("the probe didn't run ({})", if r.error.is_empty() { "no answer" } else { &r.error }) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-jsbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn machine() -> Machine {
        Machine::test()
    }

    fn try_tool(name: &str, code: &str, input: Value, reads: &[String], writes: &[String], secs: u64) -> (Ran, PathBuf) {
        let base = tmp(name);
        let dir = base.join("tool");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tool.mjs"), code).unwrap();
        let m = machine();
        let r = run(&m, &engine(&m).unwrap(), &Job { dir: &dir, file: "tool.mjs", input: &input, reads, writes, internet: false, timeout_sec: secs }, &AtomicBool::new(false));
        (r, base)
    }

    #[test]
    fn a_plain_tool_answers() {
        let (r, base) = try_tool("plain", "export async function run(input) {\n  const n = String(input.text || '').trim().split(/\\s+/).filter(Boolean).length;\n  return `${n} words`;\n}\n", json!({ "text": "one two three" }), &[], &[], 10);
        assert!(r.ok, "{r:?}");
        assert_eq!(r.out, "3 words");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn objects_come_back_as_json_and_the_default_export_runs() {
        let (r, base) = try_tool("default", "export default async (i) => ({ a: i.x * 2 });", json!({ "x": 4 }), &[], &[], 10);
        assert!(r.ok, "{r:?}");
        assert_eq!(r.out, "{\n \"a\": 8\n}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn it_reads_and_writes_only_what_its_card_allows() {
        let base = tmp("rooms");
        let allowed = base.join("in");
        let secret = base.join("secret");
        let out = base.join("out");
        for d in [&allowed, &secret, &out] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(allowed.join("a.csv"), "a,b\n1,2\n").unwrap();
        std::fs::write(secret.join("diary.txt"), "private").unwrap();
        let dir = base.join("tool");
        std::fs::create_dir_all(&dir).unwrap();
        let code = format!(
            "import fs from 'node:fs';\nimport {{ join }} from 'path';\nexport async function run(i, {{ workDir }}) {{\n  const r = {{}};\n  r.csv = fs.readFileSync({a}, 'utf8').split('\\n')[1];\n  try {{ fs.readFileSync({s}, 'utf8'); r.secret = 'leaked'; }} catch (e) {{ r.secret = e.code; }}\n  try {{ fs.writeFileSync(join({a2}, 'x.txt'), 'x'); r.write = 'wrote'; }} catch (e) {{ r.write = e.code; }}\n  fs.writeFileSync(join({o}, 'done.txt'), 'ok');\n  fs.writeFileSync(workDir + '/w.txt', 'w');\n  r.list = fs.readdirSync({a2});\n  r.ex = fs.existsSync({s});\n  return r;\n}}",
            a = serde_json::to_string(&js::ps(&allowed.join("a.csv"))).unwrap(),
            s = serde_json::to_string(&js::ps(&secret.join("diary.txt"))).unwrap(),
            a2 = serde_json::to_string(&js::ps(&allowed)).unwrap(),
            o = serde_json::to_string(&js::ps(&out)).unwrap(),
        );
        std::fs::write(dir.join("tool.mjs"), code).unwrap();
        let m = machine();
        let r = run(&m, &engine(&m).unwrap(), &Job { dir: &dir, file: "tool.mjs", input: &json!({}), reads: &[js::ps(&allowed)], writes: &[js::ps(&out)], internet: false, timeout_sec: 10 }, &AtomicBool::new(false));
        assert!(r.ok, "{r:?}");
        let got: Value = serde_json::from_str(&r.out).unwrap();
        assert_eq!(got, json!({ "csv": "1,2", "secret": "ERR_ACCESS_DENIED", "write": "ERR_ACCESS_DENIED", "list": ["a.csv"], "ex": false }));
        assert_eq!(std::fs::read_to_string(out.join("done.txt")).unwrap(), "ok");
        assert!(dir.join("work").join("w.txt").exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_blocked_call_says_the_sandbox_stopped_it() {
        let base = tmp("blocked");
        let secret = base.join("diary.txt");
        std::fs::write(&secret, "private").unwrap();
        let (r, b2) = try_tool("blocked2", &format!("import fs from 'fs';\nexport async function run() {{ return fs.readFileSync({}, 'utf8'); }}", serde_json::to_string(&js::ps(&secret)).unwrap()), json!({}), &[], &[], 10);
        assert!(!r.ok && r.blocked, "{r:?}");
        assert!(r.error.starts_with("The sandbox stopped it: Access to this API has been restricted (FileSystemRead: "), "{}", r.error);
        let _ = (std::fs::remove_dir_all(base), std::fs::remove_dir_all(b2));
    }

    #[test]
    fn no_programs_no_packages_no_internet() {
        for (code, want) in [
            ("import cp from 'node:child_process';\nexport async function run() { return 'x'; }", "It uses \"node:child_process\", which the tool runner doesn't have."),
            ("import x from 'left-pad';\nexport async function run() { return 'x'; }", "It uses \"left-pad\", which the tool runner doesn't have."),
            ("export async function run() { return typeof fetch + ' ' + typeof require + ' ' + typeof process.env.PATH; }", ""),
        ] {
            let (r, base) = try_tool("none", code, json!({}), &[], &[], 10);
            if want.is_empty() {
                assert_eq!(r.out, "undefined undefined undefined", "{r:?}");
            } else {
                assert!(!r.ok && r.error.starts_with(want), "{r:?}");
            }
            let _ = std::fs::remove_dir_all(base);
        }
    }

    #[test]
    fn a_tool_that_never_ends_is_stopped_at_its_limit() {
        let (r, base) = try_tool("loop", "export async function run() { while (true) {} }", json!({}), &[], &[], 1);
        assert!(!r.ok && r.timed_out, "{r:?}");
        assert_eq!(r.error, "It ran past its 1-second limit and was stopped.");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn nodes_parts_answer_as_node_does() {
        let code = r#"import crypto from 'node:crypto';
import zlib from 'node:zlib';
import path from 'node:path';
import { URL, fileURLToPath } from 'node:url';
import { format } from 'node:util';
import { setTimeout as wait } from 'node:timers/promises';
import os from 'node:os';
import assert from 'node:assert';
import { EventEmitter } from 'node:events';
export async function run() {
  const r = [];
  r.push(crypto.createHash('sha256').update('abc').digest('hex'));
  r.push(crypto.createHash('md5').update('abc').digest('base64'));
  r.push(crypto.createHmac('sha256', 'key').update('The quick brown fox jumps over the lazy dog').digest('hex'));
  r.push(zlib.gunzipSync(zlib.gzipSync(Buffer.from('hello hello hello'))).toString());
  r.push(zlib.inflateSync(zlib.deflateSync('zz')).toString('utf8'));
  r.push(path.posix.join('/a/b', '../c', './d.txt'), path.posix.basename('/x/y.tar.gz', '.gz'), path.posix.extname('a/b.c.md'), path.posix.relative('/a/b/c', '/a/d'), path.win32.join('C:\\a', '..', 'b'));
  const u = new URL('https://Example.com:443/a/../b?x=1&y=two#h');
  u.searchParams.set('x', '3');
  r.push(u.href, u.host, new URL('../c?q', 'http://h/a/b/').href);
  r.push(format('%s is %d and %j', 'n', 42, { a: 1 }));
  r.push(Buffer.from('hi there').toString('base64'), Buffer.from('6869', 'hex').toString(), btoa('ab'), new TextDecoder().decode(new TextEncoder().encode('é')));
  const t0 = Date.now(); await wait(30); r.push(Date.now() - t0 >= 25);
  let n = 0; await new Promise((res) => { const id = setInterval(() => { if (++n === 3) { clearInterval(id); res(); } }, 5); });
  r.push(n, typeof os.EOL, crypto.randomUUID().length);
  assert.deepStrictEqual({ a: [1] }, { a: [1] });
  const e = new EventEmitter(); let got = 0; e.on('x', (v) => { got = v; }); e.emit('x', 7); r.push(got);
  return r.join('|');
}"#;
        let (r, base) = try_tool("parts", code, json!({}), &[], &[], 20);
        assert!(r.ok, "{r:?}");
        let want = [
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "kAFQmDzST7DWlj99KOF/cg==",
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8",
            "hello hello hello",
            "zz",
            "/a/c/d.txt",
            "y.tar",
            ".md",
            "../../d",
            "C:\\b",
            "https://example.com/b?x=3&y=two#h",
            "example.com",
            "http://h/a/c?q",
            "n is 42 and {\"a\":1}",
            "aGkgdGhlcmU=",
            "hi",
            "YWI=",
            "é",
            "true",
            "3",
            "string",
            "36",
            "7",
        ];
        assert_eq!(r.out, want.join("|"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn console_output_is_kept_for_the_log() {
        let (r, base) = try_tool("log", "export async function run() { console.log('seen', { a: 1 }); return 'ok'; }", json!({}), &[], &[], 10);
        assert!(r.ok);
        assert_eq!(r.log, "seen { a: 1 }\n");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn the_probe_holds() {
        let base = tmp("probe");
        let h = probe(&machine(), &base);
        assert!(h.ok && h.net, "{h:?}");
        let _ = std::fs::remove_dir_all(base);
    }
}
