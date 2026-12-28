// The Office Hand ("Office documents and converting"): convert_file, office_read, office_make and office_edit
// (hands-office.js canRead, canWrite, outFor, planConvert, planMake, planEdit, sayChange, backup and the four tools;
// office.js routeFor, the kinds of file, officeJob, pictureJob, mediaJob, ffmpegArgs, sipsArgs).
//
// Three helpers, each started only for the job and closed straight after:
//   - LibreOffice (or Apache OpenOffice) for documents, spreadsheets and presentations, through data/office-uno.py
//     (Bob's helper, the same file), hidden, with its own profile, never running macros in the files it opens;
//   - pictures with what the system has (PowerShell's System.Drawing on Windows, sips on a Mac), WebP and every
//     picture elsewhere with FFmpeg;
//   - FFmpeg for sound and video.
//
// Every file made or changed is shown on a card first (one row per file), except a new document in the app's own
// Documents folder (inn/documents), which needs no OK, like write_file. Nothing is overwritten: a new file gets a free
// name (report-2.pdf), and a file changed in place is copied to the backups first. Only in the folders ticked for
// Hands, plus the own Documents folder; never files with keys or passwords, read-only folders or the app's settings.
//
// The programs run through OfficeRun, so tests replay what Bob's recording saw (tests/live.rs) and never start one.

use super::{jsre, unsupported, Built, Env};
use crate::hands::{self, Cx};
use crate::js;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_FILES: usize = 50;

pub const OFFICE_MISSING: &str = "There's no LibreOffice (or OpenOffice) on this PC that I can use. The user can install LibreOffice from libreoffice.org, or get it in Settings, Engines, Engine downloads, \"LibreOffice\" (about 350 MB, opt-in). I find either by myself.";
pub const FFMPEG_MISSING: &str = "Audio, video and WebP conversions need FFmpeg, which isn't set up. The user can get it in Settings, Engines, Engine downloads, \"FFmpeg\" (about 100 MB, opt-in).";

/// office-uno.py, Bob's LibreOffice helper, written beside the office profile when a job runs. Changed from Bob's:
/// Excel-style formulas go through LibreOffice's formula parser, every sheet is made before any is filled, and
/// office_read shows formulas Excel-style and dates as 2026-04-25, and a date typed as 2026-12-28 goes in as a real
/// date (Models issue 188; typed dates after Bob PR 552).
const UNO_SCRIPT: &str = include_str!("../../data/office-uno.py");

// ---------------------------------------------------------------- kinds of file (office.js)

/// DOC_KINDS: (kind, name, what it opens, what it saves as).
const DOC_KINDS: &[(&str, &str, &[&str], &[&str])] = &[
    ("writer", "text document", &["doc", "docx", "odt", "rtf", "txt", "md", "html", "htm", "wpd", "pages", "fodt", "epub"], &["pdf", "docx", "doc", "odt", "rtf", "txt", "html", "epub", "fodt"]),
    ("calc", "spreadsheet", &["xls", "xlsx", "xlsm", "ods", "csv", "tsv", "numbers", "fods"], &["pdf", "xlsx", "xls", "ods", "csv", "html", "fods"]),
    ("impress", "presentation", &["ppt", "pptx", "pps", "ppsx", "odp", "key", "fodp"], &["pdf", "pptx", "ppt", "odp", "png", "jpg", "html", "fodp"]),
    ("draw", "drawing", &["odg", "vsd", "vsdx", "cdr", "pub"], &["pdf", "odg", "png", "jpg", "svg"]),
];
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"];
/// What Windows (and a Mac's sips) read and write by themselves.
const BUILTIN_PICTURES: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff"];
const AUDIO: &[&str] = &["mp3", "wav", "ogg", "flac", "m4a", "aac", "opus", "wma"];
const VIDEO: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "wmv", "m4v"];

const NAMES: &[(&str, &str)] = &[
    ("pdf", "PDF"), ("docx", "Word document"), ("doc", "old Word document"), ("odt", "OpenDocument text"), ("rtf", "Rich Text"), ("txt", "plain text"), ("md", "Markdown"), ("html", "web page"), ("htm", "web page"), ("epub", "e-book"),
    ("xlsx", "Excel spreadsheet"), ("xls", "old Excel spreadsheet"), ("xlsm", "Excel spreadsheet with macros"), ("ods", "OpenDocument spreadsheet"), ("csv", "CSV table"), ("tsv", "tab-separated table"),
    ("pptx", "PowerPoint presentation"), ("ppt", "old PowerPoint presentation"), ("pps", "PowerPoint show"), ("ppsx", "PowerPoint show"), ("odp", "OpenDocument presentation"), ("odg", "OpenDocument drawing"), ("svg", "SVG picture"),
    ("png", "PNG picture"), ("jpg", "JPG picture"), ("jpeg", "JPG picture"), ("bmp", "BMP picture"), ("gif", "GIF"), ("tif", "TIFF picture"), ("tiff", "TIFF picture"), ("webp", "WebP picture"),
    ("mp3", "MP3 audio"), ("wav", "WAV audio"), ("ogg", "Ogg audio"), ("flac", "FLAC audio"), ("m4a", "M4A audio"), ("aac", "AAC audio"), ("opus", "Opus audio"), ("wma", "WMA audio"),
    ("mp4", "MP4 video"), ("mkv", "MKV video"), ("webm", "WebM video"), ("mov", "MOV video"), ("avi", "AVI video"), ("wmv", "WMV video"), ("m4v", "M4V video"),
    ("fodt", "flat OpenDocument text"), ("fods", "flat OpenDocument spreadsheet"), ("fodp", "flat OpenDocument presentation"), ("numbers", "Numbers spreadsheet"), ("key", "Keynote presentation"), ("pages", "Pages document"), ("wpd", "WordPerfect document"), ("vsd", "Visio drawing"), ("vsdx", "Visio drawing"), ("cdr", "CorelDRAW drawing"), ("pub", "Publisher file"),
];

/// office.js extOf: the ending, lower case, without the dot.
pub fn ext_of(p: &str) -> String {
    crate::recycle::parse_name(Path::new(p)).1.trim_start_matches('.').to_lowercase()
}

/// office.js kindName.
pub fn kind_name(ext: &str) -> String {
    NAMES.iter().find(|(e, _)| *e == ext).map_or_else(|| format!(".{ext} file"), |(_, n)| n.to_string())
}

/// office.js docKindOf.
pub fn doc_kind_of(ext: &str) -> Option<&'static str> {
    DOC_KINDS.iter().find(|k| k.2.contains(&ext)).map(|k| k.0)
}

fn doc_kind(kind: &str) -> &'static (&'static str, &'static str, &'static [&'static str], &'static [&'static str]) {
    DOC_KINDS.iter().find(|k| k.0 == kind).expect("a known kind")
}

/// How a file gets from one kind to another (office.js routeFor): Ok("office" | "picture" | "media"), or why not.
pub fn route_for(from: &str, to_ext: &str) -> Result<&'static str, String> {
    let to = match to_ext {
        "jpeg" => "jpg",
        "tif" => "tiff",
        t => t,
    };
    if to_ext.is_empty() {
        return Err("Say what to turn it into, like pdf, docx or mp3.".into());
    }
    if from == to || (from == "jpeg" && to == "jpg") || (from == "tif" && to == "tiff") {
        return Err(format!("It's already a {}.", kind_name(from)));
    }
    if let Some(dk) = doc_kind_of(from) {
        let k = doc_kind(dk);
        if k.3.contains(&to) {
            return Ok("office");
        }
        return Err(format!("A {} ({}) can be turned into: {}.", k.1, kind_name(from), k.3.join(", ")));
    }
    if from == "pdf" {
        return Err("I can't turn a PDF back into a good Word file, because the layout breaks. I can read its words (office_read) and make a new Word document from them (office_make) instead.".into());
    }
    if PICTURES.contains(&from) {
        if PICTURES.contains(&to) {
            return Ok("picture");
        }
        if to == "pdf" {
            return Ok("office");
        }
        return Err("A picture can be turned into: png, jpg, bmp, gif, tiff, webp, pdf.".into());
    }
    if AUDIO.contains(&from) {
        if AUDIO.contains(&to) {
            return Ok("media");
        }
        return Err(format!("Sound can be turned into: {}.", AUDIO.iter().filter(|x| **x != "wma").copied().collect::<Vec<_>>().join(", ")));
    }
    if VIDEO.contains(&from) || from == "gif" {
        if VIDEO.contains(&to) || AUDIO.contains(&to) || to == "gif" {
            return Ok("media");
        }
        return Err(format!("A video can be turned into another video ({}), a GIF, or just its sound (mp3, wav...).", VIDEO.iter().filter(|x| **x != "wmv").copied().collect::<Vec<_>>().join(", ")));
    }
    Err(format!("I don't know how to convert a {}.", kind_name(from)))
}

// ---------------------------------------------------------------- the helpers and how they run

/// The office program found on this computer, with the Python that drives it (office.js findOffice).
#[derive(Debug, Clone)]
pub struct Office {
    pub soffice: String,
    pub python: String,
    pub name: String,
    pub dir: String,
}

/// What a helper program left: its exit code (None when it was stopped by a signal), its outputs.
#[derive(Debug, Clone, Default)]
pub struct Done {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// How a helper ended when it didn't end by itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Cut {
    /// The stop button.
    Stopped,
    /// It ran past its time.
    TimedOut,
    /// It couldn't start: Node's words.
    NoStart(String),
}

/// Runs the helpers. The app's is Real; tests pass one that replays a recording.
pub trait OfficeRun: Send + Sync {
    /// office-uno.py with this job on its input, run by the office's Python.
    fn uno(&self, o: &Office, profile: &Path, job: &Value, stop: &AtomicBool, timeout: Duration) -> Result<Done, Cut>;
    /// Any other helper (FFmpeg, PowerShell, sips) with these extra environment values.
    fn program(&self, exe: &str, args: &[String], env: &[(String, String)], stop: &AtomicBool, timeout: Duration) -> Result<Done, Cut>;
}

/// The real helpers, one office job at a time (they share the office profile; two at once would fight over it).
pub struct Real;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn spawn_wait(mut c: std::process::Command, exe: &str, input: &[u8], stop: &AtomicBool, timeout: Duration) -> Result<Done, Cut> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    crate::no_data_out::apply(&mut c);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group, so stopping it ends a LibreOffice it started too.
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, as Node's windowsHide
    }
    let mut kid = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| Cut::NoStart(crate::runner::spawn_words(exe, &e)))?;
    if let Some(mut si) = kid.stdin.take() {
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = si.write_all(&input);
        });
    }
    let read = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut v);
            }
            v
        })
    };
    let out = read(kid.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = read(kid.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let began = Instant::now();
    loop {
        match kid.try_wait() {
            Ok(Some(st)) => {
                let text = |h: std::thread::JoinHandle<Vec<u8>>| String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned();
                return Ok(Done { code: st.code(), stdout: text(out), stderr: text(err) });
            }
            Ok(None) if stop.load(Ordering::SeqCst) => {
                super::run_code::kill_tree(&mut kid);
                return Err(Cut::Stopped);
            }
            Ok(None) if began.elapsed() >= timeout => {
                super::run_code::kill_tree(&mut kid);
                return Err(Cut::TimedOut);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(e) => return Err(Cut::NoStart(e.to_string())),
        }
    }
}

impl OfficeRun for Real {
    fn uno(&self, o: &Office, profile: &Path, job: &Value, stop: &AtomicBool, timeout: Duration) -> Result<Done, Cut> {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        // The helper sits beside the profile, written fresh when it differs from the one built in.
        let script = profile.parent().unwrap_or(profile).join("office-uno.py");
        if std::fs::read_to_string(&script).ok().as_deref() != Some(UNO_SCRIPT) {
            let _ = std::fs::create_dir_all(script.parent().unwrap_or(profile));
            std::fs::write(&script, UNO_SCRIPT).map_err(|e| Cut::NoStart(format!("couldn't write the office helper: {e}")))?;
        }
        let mut c = std::process::Command::new(&o.python);
        c.arg(&script).env("BOB_SOFFICE", &o.soffice).env("BOB_OFFICE_PROFILE", profile).env("PYTHONIOENCODING", "utf-8").env_remove("PYTHONHOME").env_remove("PYTHONPATH");
        // LibreOffice's own Python needs its program folder first.
        if cfg!(windows) {
            let path = std::env::var("PATH").unwrap_or_default();
            c.env("PATH", format!("{};{path}", o.dir));
        }
        if !o.dir.is_empty() && Path::new(&o.dir).is_dir() {
            c.current_dir(&o.dir);
        }
        spawn_wait(c, &o.python, serde_json::to_string(job).unwrap_or_default().as_bytes(), stop, timeout)
    }

    fn program(&self, exe: &str, args: &[String], env: &[(String, String)], stop: &AtomicBool, timeout: Duration) -> Result<Done, Cut> {
        let mut c = std::process::Command::new(exe);
        c.args(args);
        for (k, v) in env {
            c.env(k, v);
        }
        spawn_wait(c, exe, b"", stop, timeout)
    }
}

// ---------------------------------------------------------------- the job's surroundings

/// The settings, the computer, the clock and the helpers an Office job needs.
pub struct Ox<'a> {
    pub cx: Cx<'a>,
    pub env: &'a Env,
    pub now: i64,
    pub run: Arc<dyn OfficeRun>,
    pub stop: &'a AtomicBool,
}

impl<'a> Ox<'a> {
    pub fn new(env: &'a Env, now: i64, run: Arc<dyn OfficeRun>, stop: &'a AtomicBool) -> Built<Ox<'a>> {
        let Some(m) = env.machine.as_ref() else { return unsupported("the Office Hand without the computer's details") };
        Ok(Ox { cx: Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() }, env, now, run, stop })
    }
    fn cfg(&self) -> &Value {
        &self.env.cfg
    }
    fn os(&self) -> &'static str {
        match self.env.os {
            super::Os::Win => "win",
            super::Os::Mac => "mac",
            super::Os::Linux => "linux",
        }
    }
    fn office(&self) -> Option<Office> {
        let f = crate::setup::find_office(self.cfg(), self.cx.m)?;
        let win = self.os() == "win";
        let python = if f.where_ == "set" {
            self.cx.m.env("BOB_OFFICE_PYTHON").filter(|p| !p.is_empty()).map(str::to_string).unwrap_or_else(|| (if win { "python.exe" } else { "python3" }).to_string())
        } else {
            // A Python beside it (Windows), the app's own on a Mac, else the system's python3 (with python3-uno).
            let dir = Path::new(&f.dir);
            let exists = |p: &Path| (self.cx.m.outside_exists)(p) || js::exists(p);
            ["python.exe", "python", "python3"].iter().map(|n| dir.join(n)).find(|p| exists(p)).map(|p| js::ps(&p)).or_else(|| {
                let mac = dir.join("..").join("Resources").join("python");
                (f.dir.ends_with("Contents/MacOS") && exists(&mac)).then(|| js::ps(&mac))
            }).unwrap_or_else(|| if exists(Path::new("/usr/bin/python3")) { "/usr/bin/python3".into() } else { "python3".into() })
        };
        let soffice = f.exe.clone();
        Some(Office { soffice, python, name: f.name.clone(), dir: f.dir })
    }
    pub(crate) fn ffmpeg(&self) -> Option<String> {
        crate::setup::find_ffmpeg(self.cfg(), self.cx.m).map(|f| f.exe)
    }
    /// FFmpeg's program, when it is set up (Save as asks before converting).
    pub(crate) fn ffmpeg_exe(&self) -> Option<String> {
        self.ffmpeg()
    }
    /// "win", "mac" or "linux".
    pub(crate) fn os_key(&self) -> &'static str {
        self.os()
    }
    fn today(&self) -> String {
        super::run_tools::ymd(self.now)
    }
}

/// hands-office.js officeDir: the app's own Documents folder.
pub fn office_dir(cfg: &Value) -> PathBuf {
    Path::new(&js::string_or_empty(cfg.get("innDir"))).join("documents")
}

fn off(ox: &Ox) -> Result<(), String> {
    if hands::hand_on(ox.cfg(), "office", ox.os()) {
        Ok(())
    } else {
        Err(hands::hand_off_why(ox.cfg(), "office", ox.os()))
    }
}

/// hands-office.js kb.
pub fn kb(n: u64) -> String {
    let n = n as f64;
    if n >= 1024.0 * 1024.0 {
        format!("{} MB", crate::everyday::to_fixed(n / 1024.0 / 1024.0, 1))
    } else {
        format!("{} KB", (n / 1024.0).round().max(1.0))
    }
}

fn size_of(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn has_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

fn full(p: Option<&Value>) -> Result<PathBuf, String> {
    let p = match p {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Err("A full file path is needed.".into()),
    };
    if !js::is_abs(&p) && !has_drive(&p) {
        return Err(format!("Please give a full path, like C:\\Users\\you\\Documents\\report.docx (got \"{p}\")."));
    }
    Ok(js::resolve(Path::new(&p)))
}

fn full_str(p: &str) -> Result<PathBuf, String> {
    full(Some(&json!(p)))
}

/// util.js freeName: name-2.ext, name-3.ext ... while the name is on the disk or already taken by this plan.
pub fn free_name(p: &Path, taken: &HashSet<String>) -> PathBuf {
    let (name, ext) = crate::recycle::parse_name(p);
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut c = p.to_path_buf();
    let mut i = 2;
    while c.exists() || taken.contains(&js::ps(&c).to_lowercase()) {
        c = dir.join(format!("{name}-{i}{ext}"));
        i += 1;
    }
    c
}

/// hands-office.js canRead: anywhere files may be read, the Hands folders and the own Documents folder.
pub fn can_read(ox: &Ox, p: Option<&Value>) -> Result<PathBuf, String> {
    let f = full(p)?;
    let fs = js::ps(&f);
    if hands::is_sensitive(&ox.cx, &fs) {
        return Err("That file holds keys or passwords, so it stays off-limits to me.".into());
    }
    let mut roots: Vec<String> = ox.cfg().get("readRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    roots.extend(hands::hands_roots(&ox.cx));
    roots.push(js::ps(&office_dir(ox.cfg())));
    if !hands::inside_any(ox.cx.m, &roots, &fs) {
        return Err(format!("I'm not allowed to open files in {}. You can tick that folder in Settings, Hands.", js::ps(f.parent().unwrap_or(&f))));
    }
    if !f.exists() {
        return Err(format!("There's no file at {fs}."));
    }
    if f.is_dir() {
        return Err(format!("{fs} is a folder. Give me a file."));
    }
    Ok(f)
}

/// hands-office.js canWrite: the Hands folders and the own Documents folder; never read-only folders or its own.
pub fn can_write(ox: &Ox, f: &Path) -> Result<PathBuf, String> {
    let f = full_str(&js::ps(f))?;
    let fs = js::ps(&f);
    if hands::is_sensitive(&ox.cx, &fs) {
        return Err("That file holds keys or passwords, so it stays off-limits to me.".into());
    }
    if js::resolve(&ox.env.home.data_dir.join("settings.json")) == f {
        return Err("That's my own settings file, which I can't change.".into());
    }
    let mut ro = hands::read_only_roots(ox.cfg());
    ro.push(js::ps(&ox.cx.m.app_dir));
    ro.push(js::string_or_empty(ox.cfg().get("dataDir")));
    ro.retain(|r| !r.is_empty());
    if hands::inside_any(ox.cx.m, &ro, &fs) {
        return Err(format!("{fs} is read-only for me."));
    }
    let mut roots = hands::hands_roots(&ox.cx);
    roots.push(js::ps(&office_dir(ox.cfg())));
    if !hands::inside_any(ox.cx.m, &roots, &fs) {
        return Err(format!("I can only save in: {}. You can tick more folders in Settings, Hands.", roots.join("; ")));
    }
    Ok(f)
}

/// path.basename.
fn base(p: &str) -> String {
    Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

// ---------------------------------------------------------------- converting (planConvert)

/// One row of a plan: one file and what happens to it.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: String,
    pub op: String,
    pub from: String,
    pub to: String,
    pub note: String,
    pub blocked: String,
    pub route: String,
}

impl Row {
    fn shown(&self) -> Value {
        let mut r = json!({ "id": self.id, "op": self.op, "from": self.from, "to": self.to, "note": self.note });
        if !self.blocked.is_empty() {
            r["blocked"] = json!(self.blocked);
        }
        r
    }
}

/// What a job would do: the rows, the card's label, and for a conversion its new ending.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub rows: Vec<Row>,
    pub to: String,
    pub label: String,
    /// make and edit: the job office-uno.py gets.
    pub job: Value,
    /// make: the new file is in the own Documents folder (no card).
    pub mine: bool,
}

fn to_of(args: &Value) -> String {
    js::string_or_empty(args.get("to")).to_lowercase().trim_start_matches('.').trim().to_string()
}

/// outFor: the folder asked for, else beside the original if it may save there, else the own Documents folder.
fn out_for(ox: &Ox, src: &Path, to: &str, folder: Option<&Value>, taken: &HashSet<String>, new_name: &str) -> Result<PathBuf, String> {
    let own = base(new_name.trim());
    let name = if !own.is_empty() { format!("{}.{to}", crate::recycle::parse_name(Path::new(&own)).0) } else { format!("{}.{to}", crate::recycle::parse_name(src).0) };
    let asked = folder.filter(|f| js::truthy(Some(f)));
    let mut dir = match asked {
        Some(f) => full(Some(f))?,
        None => src.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    if asked.is_none() && can_write(ox, &dir.join(&name)).is_err() {
        dir = office_dir(ox.cfg());
    }
    Ok(free_name(&dir.join(name), taken))
}

fn helper_for(route: &str) -> &'static str {
    match route {
        "office" => "LibreOffice",
        "media" => "FFmpeg",
        _ => "Windows",
    }
}

fn first_sentence(s: &str) -> String {
    format!("{}.", s.split(". The user").next().unwrap_or(s))
}

/// planConvert: one row per file; blocked rows say why.
pub fn plan_convert(ox: &Ox, args: &Value) -> Result<Plan, String> {
    let mut paths: Vec<String> = match args.get("paths").filter(|v| js::truthy(Some(v))).or_else(|| args.get("path").filter(|v| js::truthy(Some(v)))) {
        Some(Value::Array(a)) => a.iter().filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).collect(),
        Some(v) => vec![js::string(Some(v))],
        None => Vec::new(),
    };
    paths.retain(|p| !p.is_empty());
    if paths.is_empty() {
        return Err("Which files? Give their full paths.".into());
    }
    if paths.len() > MAX_FILES {
        return Err(format!("That's {} files; I do up to {MAX_FILES} at a time.", paths.len()));
    }
    let to = to_of(args);
    let office = ox.office();
    let ffmpeg = ox.ffmpeg();
    let mut taken: HashSet<String> = HashSet::new();
    let one_name = if paths.len() == 1 { js::string_or_empty(args.get("name")) } else { String::new() };
    let mut rows = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        let mut row = Row { id: (i + 1).to_string(), op: "convert".into(), from: p.clone(), ..Default::default() };
        let r = (|| -> Result<(), String> {
            let src = can_read(ox, Some(&json!(p)))?;
            row.from = js::ps(&src);
            let from = ext_of(&row.from);
            let route = route_for(&from, &to)?;
            if route == "office" && office.is_none() {
                return Err(first_sentence(OFFICE_MISSING));
            }
            let builtin_os = ox.os() == "win" || ox.os() == "mac";
            if (route == "media" || (route == "picture" && (!builtin_os || from == "webp" || to == "webp"))) && ffmpeg.is_none() {
                return Err(first_sentence(FFMPEG_MISSING));
            }
            let out = can_write(ox, &out_for(ox, &src, &to, args.get("folder"), &taken, &one_name)?)?;
            row.to = js::ps(&out);
            taken.insert(row.to.to_lowercase());
            row.route = route.into();
            let mut note = format!("{} to {}, with {}", kind_name(&from), kind_name(&to), helper_for(route));
            if js::truthy(args.get("width")) {
                note.push_str(&format!(", {} px wide at most", js::string(Some(&js::num(js::number(args.get("width")))))));
            }
            let (st, en) = (js::string_or_empty(args.get("start")), js::string_or_empty(args.get("end")));
            if !st.is_empty() || !en.is_empty() {
                note.push_str(&format!(", from {} to {}", if st.is_empty() { "the start" } else { &st }, if en.is_empty() { "the end" } else { &en }));
            }
            row.note = note;
            Ok(())
        })();
        if let Err(e) = r {
            row.blocked = e;
        }
        rows.push(row);
    }
    let ok: Vec<&Row> = rows.iter().filter(|r| r.blocked.is_empty()).collect();
    if ok.is_empty() {
        return Err(if rows.len() == 1 { rows[0].blocked.clone() } else { format!("None of those can be converted: {}", rows.iter().map(|r| format!("{} ({})", base(&r.from), r.blocked)).collect::<Vec<_>>().join("; ")) });
    }
    let what = if ok.len() == 1 { base(&ok[0].from) } else { format!("{} files", ok.len()) };
    let label = format!("Convert {what} to {}", kind_name(&to));
    Ok(Plan { rows, to, label, ..Default::default() })
}

// ---------------------------------------------------------------- making and changing documents

const KIND_WORDS: &[(&str, &str, &str)] = &[("writer", "text document", "docx"), ("calc", "spreadsheet", "xlsx"), ("impress", "presentation", "pptx")];

fn kind_words(kind: &str) -> Option<(&'static str, &'static str)> {
    KIND_WORDS.iter().find(|k| k.0 == kind).map(|k| (k.1, k.2))
}

fn ops_of(kind: &str) -> &'static [&'static str] {
    match kind {
        "writer" => &["replace", "append"],
        "calc" => &["replace", "set_cells", "add_rows", "add_sheet"],
        "impress" => &["replace", "add_slide", "delete_slide"],
        _ => &[],
    }
}

/// JavaScript's length (UTF-16 units).
fn jlen(s: &str) -> usize {
    s.encode_utf16().count()
}

/// hands-office.js clip.
fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    } else {
        s.to_string()
    }
}

/// `[].concat(v || [])`.
fn list(v: Option<&Value>) -> Vec<Value> {
    js::concat_list(v.filter(|x| js::truthy(Some(x))))
}

fn clean_sheets(sheets: Option<&Value>) -> Value {
    let all = list(sheets);
    Value::Array(
        all.iter()
            .take(30)
            .enumerate()
            .map(|(i, s)| {
                let dflt = format!("Sheet{}", i + 1);
                let raw = s.get("name").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| dflt.clone());
                let name: String = jsre::replace(r"[[\]*?:/\\]", "g", &raw, "").chars().take(31).collect();
                let rows: Vec<Value> = list(s.get("rows")).into_iter().take(20000).map(|r| match r {
                    Value::Array(a) => Value::Array(a.into_iter().take(500).collect()),
                    other => json!([other]),
                }).collect();
                json!({ "name": if name.is_empty() { dflt } else { name }, "rows": rows, "header": s.get("header") != Some(&Value::Bool(false)) })
            })
            .collect(),
    )
}

fn clean_slides(slides: Option<&Value>) -> Value {
    Value::Array(
        list(slides)
            .iter()
            .take(200)
            .map(|s| {
                json!({
                    "title": js::string_or_empty(s.get("title")),
                    "bullets": list(s.get("bullets")).iter().map(|b| js::string(Some(b))).take(40).collect::<Vec<_>>(),
                    "notes": js::string_or_empty(s.get("notes")),
                })
            })
            .collect(),
    )
}

/// planMake.
pub fn plan_make(ox: &Ox, args: &Value) -> Result<Plan, String> {
    let kind = js::string_or_empty(args.get("kind")).to_lowercase();
    let Some((words, dflt_ext)) = kind_words(&kind) else { return Err("kind must be writer (text document), calc (spreadsheet) or impress (presentation).".into()) };
    let mut out = if js::truthy(args.get("path")) {
        full(args.get("path"))?
    } else {
        let raw = args.get("name").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| words.to_string());
        let cleaned = jsre::replace(r"\s+", "g", jsre::replace(r"[^\w .-]+", "g", &raw, "").trim(), "-");
        let mut n: String = cleaned.chars().take(60).collect();
        if n.is_empty() {
            n = "document".into();
        }
        office_dir(ox.cfg()).join(format!("{n}-{}.{dflt_ext}", ox.today()))
    };
    if crate::recycle::parse_name(&out).1.is_empty() {
        out = PathBuf::from(format!("{}.{dflt_ext}", js::ps(&out)));
    }
    let ext = ext_of(&js::ps(&out));
    let k = doc_kind(&kind);
    if !k.3.contains(&ext.as_str()) {
        return Err(format!("A {words} can be saved as: {}.", k.3.join(", ")));
    }
    let out = can_write(ox, &free_name(&out, &HashSet::new()))?;
    let outs = js::ps(&out);
    let mut job = json!({ "op": "make", "kind": kind, "out": outs });
    let what = match kind.as_str() {
        "writer" => {
            let text = js::string_or_empty(args.get("text"));
            if text.trim().is_empty() {
                return Err("The document is empty. Give its text (Markdown is fine: # headings, - bullets, | tables |, **bold**).".into());
            }
            let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
            let heads = lines.iter().filter(|l| jsre::test(r"^#{1,6}\s", "", l)).count();
            let plain = lines.iter().filter(|l| !l.trim().is_empty() && !jsre::test(r"^#|^\|", "", l.trim())).count();
            let tables = lines.iter().any(|l| jsre::test(r"^\s*\|", "", l));
            let n = jlen(&text);
            job["text"] = json!(text);
            format!("{heads} headings, {plain} lines, {}{n} characters", if tables { "tables, " } else { "" })
        }
        "calc" => {
            let sheets = clean_sheets(args.get("sheets"));
            let arr = sheets.as_array().cloned().unwrap_or_default();
            if arr.is_empty() || !arr.iter().any(|s| s["rows"].as_array().is_some_and(|r| !r.is_empty())) {
                return Err("The spreadsheet is empty. Give sheets: [{ name, rows: [[...], ...] }].".into());
            }
            job["sheets"] = sheets;
            arr.iter().map(|s| format!("sheet \"{}\" {} rows", js::string(s.get("name")), s["rows"].as_array().map_or(0, Vec::len))).collect::<Vec<_>>().join(", ")
        }
        _ => {
            let slides = clean_slides(args.get("slides"));
            let arr = slides.as_array().cloned().unwrap_or_default();
            if arr.is_empty() {
                return Err("The presentation has no slides. Give slides: [{ title, bullets, notes }].".into());
            }
            job["slides"] = slides;
            let first: Vec<String> = arr.iter().take(4).map(|s| format!("\"{}\"", clip(&js::string(s.get("title")), 30))).collect();
            format!("{} slide{}: {}{}", arr.len(), if arr.len() == 1 { "" } else { "s" }, first.join(", "), if arr.len() > 4 { "…" } else { "" })
        }
    };
    let mine = hands::inside_any(ox.cx.m, &[js::ps(&office_dir(ox.cfg()))], &outs);
    let row = Row { id: "1".into(), op: "create".into(), from: "(new)".into(), to: outs, note: format!("{}: {what}", kind_name(&ext)), ..Default::default() };
    Ok(Plan { rows: vec![row], label: format!("Make a new {words}"), job, mine, ..Default::default() })
}

/// sayChange: one change in words for the card.
fn say_change(c: &Value) -> String {
    let s = |k: &str| js::string_or_empty(c.get(k));
    match c["op"].as_str().unwrap_or("") {
        "replace" => format!("Replace \"{}\" with \"{}\" everywhere", clip(&js::string(c.get("find")), 40), clip(&js::string(c.get("replace")), 40)),
        "append" => format!("Add at the end: \"{}\"", clip(&jsre::replace(r"\s+", "g", &s("text"), " "), 70)),
        "set_cells" => {
            let cells = c.get("cells").and_then(Value::as_object).cloned().unwrap_or_default();
            let k: Vec<&String> = cells.keys().collect();
            let shown: Vec<String> = k.iter().take(5).map(|x| format!("{x} = {}", clip(&js::string(cells.get(*x)), 20))).collect();
            format!("Set {} cell{}{}: {}{}", k.len(), if k.len() == 1 { "" } else { "s" }, if s("sheet").is_empty() { String::new() } else { format!(" on {}", s("sheet")) }, shown.join(", "), if k.len() > 5 { "…" } else { "" })
        }
        "add_rows" => format!("Add {} row(s) at the bottom{}", list(c.get("rows")).len(), if s("sheet").is_empty() { String::new() } else { format!(" of {}", s("sheet")) }),
        "add_sheet" => {
            let n = c.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
            format!("Add a sheet \"{}\"{}", clip(&js::string(c.get("name")), 30), if n > 0 { format!(" with {n} rows") } else { String::new() })
        }
        "add_slide" => format!("Add a slide \"{}\"{}", clip(&js::string(c.get("title")), 40), if js::truthy(c.get("at")) { format!(" as slide {}", js::string(c.get("at"))) } else { " at the end".into() }),
        "delete_slide" => format!("Remove slide {}", js::string(c.get("number"))),
        other => other.to_string(),
    }
}

/// planEdit.
pub fn plan_edit(ox: &Ox, args: &Value) -> Result<Plan, String> {
    let src = can_read(ox, args.get("path"))?;
    let srcs = js::ps(&src);
    let ext = ext_of(&srcs);
    let kind = doc_kind_of(&ext).unwrap_or("");
    let ops = ops_of(kind);
    if ops.is_empty() {
        return Err(format!("I can change text documents, spreadsheets and presentations, not a {}.", kind_name(&ext)));
    }
    let words = kind_words(kind).map_or("", |k| k.0);
    let changes: Vec<Value> = list(args.get("changes"))
        .into_iter()
        .take(100)
        .map(|c| {
            let mut o = c.as_object().cloned().unwrap_or_default();
            let op = js::string_or_empty(c.get("op")).to_lowercase();
            o.insert("op".into(), json!(op));
            Value::Object(o)
        })
        .collect();
    if changes.is_empty() {
        return Err("No changes given.".into());
    }
    for c in &changes {
        let op = c["op"].as_str().unwrap_or("");
        if !ops.contains(&op) {
            return Err(format!("\"{}\" doesn't work on a {words}. It can do: {}.", if op.is_empty() { "(none)" } else { op }, ops.join(", ")));
        }
        if op == "replace" && js::string_or_empty(c.get("find")).is_empty() {
            return Err("replace needs the text to find.".into());
        }
        if op == "set_cells" {
            let cells = c.get("cells").and_then(Value::as_object);
            if cells.is_none_or(|o| o.is_empty()) {
                return Err("set_cells needs cells, like { \"B2\": 42 }.".into());
            }
            for k in cells.into_iter().flat_map(|o| o.keys()) {
                if !jsre::test(r"^[A-Za-z]{1,3}\d{1,7}$", "", k) {
                    return Err(format!("{k} isn't a cell name like B2."));
                }
            }
        }
        if op == "delete_slide" && !(js::number(c.get("number")) >= 1.0) {
            return Err("delete_slide needs the slide number.".into());
        }
    }
    let save_as = if js::truthy(args.get("save_as")) { Some(can_write(ox, &free_name(&full(args.get("save_as"))?, &HashSet::new()))?) } else { None };
    if save_as.is_none() {
        can_write(ox, &src)?;
    }
    if let Some(s) = &save_as {
        let se = ext_of(&js::ps(s));
        if doc_kind_of(&se) != Some(kind) && se != "pdf" {
            return Err(format!("A {words} can be saved as: {}.", doc_kind(kind).3.join(", ")));
        }
    }
    if save_as.is_none() && jsre::test(r"^(xlsm|docm|pptm)$", "", &ext) {
        return Err("Macro files are only saved as a new copy, because changing them in place would lose the macros. (For you, Bob: give save_as a new name, like the same name ending in .xlsx.)".into());
    }
    let out = save_as.as_ref().map(|p| js::ps(p)).unwrap_or_default();
    let said: Vec<String> = changes.iter().map(say_change).collect();
    let note = format!("{}.{}", said.join("; "), if save_as.is_some() { " The original stays as it is." } else { " (a backup is kept)" });
    let label = if save_as.is_some() { format!("Change a copy of {}", base(&srcs)) } else { format!("Change {}", base(&srcs)) };
    let row = Row { id: "1".into(), op: "edit".into(), from: srcs.clone(), to: if out.is_empty() { srcs.clone() } else { out.clone() }, note, ..Default::default() };
    Ok(Plan { rows: vec![row], label, job: json!({ "op": "edit", "src": srcs, "out": out, "changes": changes }), ..Default::default() })
}

/// The card for a plan (hands-office.js card): its text and the rows.
pub fn card(label: &str, rows: &[Row], extra: &str) -> (String, Value) {
    (format!("{label}{extra}"), json!({ "plan": rows.iter().map(Row::shown).collect::<Vec<_>>(), "hand": true }))
}

/// The tool's check: the plan (kept for the run) and its card, None when no card is needed (a new document in the own
/// Documents folder), or why not (Node throws).
pub fn check(ox: &Ox, name: &str, args: &Value) -> Result<(Plan, Option<(String, Value)>), String> {
    off(ox)?;
    match name {
        "convert_file" => {
            let p = plan_convert(ox, args)?;
            let c = card(&p.label, &p.rows, ". The originals stay as they are, and nothing is overwritten.");
            Ok((p, Some(c)))
        }
        "office_make" => {
            let p = plan_make(ox, args)?;
            if ox.office().is_none() {
                return Err(OFFICE_MISSING.into());
            }
            let c = (!p.mine).then(|| card(&p.label, &p.rows, ". Nothing is overwritten."));
            Ok((p, c))
        }
        "office_edit" => {
            let p = plan_edit(ox, args)?;
            if ox.office().is_none() {
                return Err(OFFICE_MISSING.into());
            }
            let c = card(&p.label, &p.rows, "");
            Ok((p, Some(c)))
        }
        _ => Ok((Plan::default(), None)),
    }
}

// ---------------------------------------------------------------- running the jobs

const OFFICE_TIMEOUT: Duration = Duration::from_secs(180);
const PICTURE_TIMEOUT: Duration = Duration::from_secs(60);
const MEDIA_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// officeJob: one job in LibreOffice through office-uno.py; the helper's answer, or a plain reason.
fn office_job(ox: &Ox, job: &Value) -> Result<Value, String> {
    let Some(o) = ox.office() else { return Err(OFFICE_MISSING.into()) };
    if ox.stop.load(Ordering::SeqCst) {
        return Err("Stopped.".into());
    }
    let agent = js::string_or_empty(ox.cfg().get("agentDir"));
    let profile = if agent.is_empty() { std::env::temp_dir().join("office-profile") } else { Path::new(&agent).join("office-profile") };
    let d = match ox.run.uno(&o, &profile, job, ox.stop, OFFICE_TIMEOUT) {
        Ok(d) => d,
        Err(Cut::Stopped) => return Err("Stopped.".into()),
        Err(Cut::TimedOut) => return Err(format!("LibreOffice took longer than {} minutes, so I stopped it.", (OFFICE_TIMEOUT.as_secs_f64() / 60.0).round().max(1.0))),
        Err(Cut::NoStart(e)) => return Err(format!("Couldn't start {}'s helper: {e}", o.name)),
    };
    let line = d.stdout.trim().lines().filter(|l| l.starts_with('{')).last().map(str::to_string);
    let ans = line.and_then(|l| serde_json::from_str::<Value>(&l).ok()).filter(|v| !v.is_null());
    let Some(ans) = ans else {
        if jsre::test(r"No module named '?uno", "i", &d.stderr) {
            return Err(format!("{0}'s Python can't find its office bridge (uno). Reinstalling {0} usually fixes it.", o.name));
        }
        let last = d.stderr.trim().lines().last().unwrap_or("").to_string();
        return Err(format!("{} stopped without an answer. {last}", o.name).trim().to_string());
    };
    if ans.get("ok") != Some(&Value::Bool(true)) {
        let e = js::string_or_empty(ans.get("error"));
        return Err(if e.is_empty() { "LibreOffice said no, without a reason.".into() } else { e });
    }
    Ok(ans)
}

const TIME: &str = r"^(?:\d{1,2}:)?\d{1,2}:\d{2}(?:\.\d+)?$|^\d+(?:\.\d+)?$";

fn audio_out(to: &str) -> &'static [&'static str] {
    match to {
        "mp3" => &["-c:a", "libmp3lame", "-q:a", "2"],
        "ogg" => &["-c:a", "libvorbis", "-q:a", "5"],
        "opus" => &["-c:a", "libopus", "-b:a", "128k"],
        "flac" => &["-c:a", "flac"],
        "wav" => &["-c:a", "pcm_s16le"],
        "m4a" | "aac" => &["-c:a", "aac", "-b:a", "192k"],
        _ => &[],
    }
}

fn video_out(to: &str) -> &'static [&'static str] {
    match to {
        "mp4" => &["-c:v", "libx264", "-crf", "20", "-preset", "medium", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"],
        "m4v" | "mov" => &["-c:v", "libx264", "-crf", "20", "-preset", "medium", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"],
        "mkv" => &["-c:v", "libx264", "-crf", "20", "-preset", "medium", "-c:a", "aac", "-b:a", "192k"],
        "webm" => &["-c:v", "libvpx-vp9", "-crf", "32", "-b:v", "0", "-c:a", "libopus", "-b:a", "128k"],
        "avi" => &["-c:v", "mpeg4", "-q:v", "3", "-c:a", "libmp3lame", "-q:a", "3"],
        "wmv" => &["-c:v", "wmv2", "-b:v", "2M", "-c:a", "wmav2", "-b:a", "160k"],
        _ => &[],
    }
}

fn width_of(v: Option<&Value>) -> u64 {
    let w = js::number(v);
    if w.is_finite() && w > 0.0 {
        w.round() as u64
    } else {
        0
    }
}

/// office.js ffmpegArgs: the FFmpeg line for one job.
pub fn ffmpeg_args(src: &str, out: &str, start: &str, end: &str, width: u64, picture: bool) -> Result<Vec<String>, String> {
    let to = ext_of(out);
    for t in [start, end] {
        if !t.is_empty() && !jsre::test(TIME, "", t) {
            return Err(format!("\"{t}\" isn't a time like 1:30 or 90."));
        }
    }
    let mut a: Vec<String> = ["-hide_banner", "-nostdin", "-n", "-loglevel", "error", "-i", src].iter().map(|s| s.to_string()).collect();
    if !start.is_empty() {
        a.extend(["-ss".into(), start.into()]);
    }
    if !end.is_empty() {
        a.extend(["-to".into(), end.into()]);
    }
    let push = |a: &mut Vec<String>, xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    if picture {
        if width > 0 {
            a.extend(["-vf".into(), format!("scale='min({width},iw)':-2")]);
        }
        push(&mut a, &["-frames:v", "1"]);
        if to == "webp" {
            push(&mut a, &["-c:v", "libwebp", "-quality", "88"]);
        }
        if to == "jpg" || to == "jpeg" {
            push(&mut a, &["-q:v", "2"]);
        }
    } else if AUDIO.contains(&to.as_str()) {
        push(&mut a, &["-vn"]);
        push(&mut a, audio_out(&to));
    } else if to == "gif" {
        let scale = if width > 0 { format!("scale='min({width},iw)':-2:flags=lanczos") } else { "scale='min(720,iw)':-2:flags=lanczos".into() };
        a.extend(["-an".into(), "-vf".into(), format!("fps=12,{scale},split[a][b];[a]palettegen[p];[b][p]paletteuse")]);
    } else {
        if width > 0 {
            a.extend(["-vf".into(), format!("scale='min({width},iw)':-2")]);
        }
        push(&mut a, video_out(&to));
    }
    a.push(out.into());
    Ok(a)
}

/// office.js sipsArgs: a Mac's own picture converter.
pub fn sips_args(src: &str, out: &str, width: u64, quality: u64) -> Vec<String> {
    let to = match ext_of(out).as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpeg",
        "bmp" => "bmp",
        "gif" => "gif",
        _ => "tiff",
    };
    let mut a: Vec<String> = vec!["-s".into(), "format".into(), to.into()];
    if to == "jpeg" {
        a.extend(["-s".into(), "formatOptions".into(), quality.clamp(30, 100).to_string()]);
    }
    if width > 0 {
        a.extend(["--resampleWidth".into(), width.to_string()]);
    }
    a.extend([src.into(), "--out".into(), out.into()]);
    a
}

/// mediaJob: sound, video (and pictures elsewhere) with FFmpeg. A file left half made is removed.
pub(crate) fn media_job(ox: &Ox, src: &str, out: &str, args: &Value, picture: bool) -> Result<(), String> {
    let Some(exe) = ox.ffmpeg() else { return Err(FFMPEG_MISSING.into()) };
    let (start, end) = if picture { (String::new(), String::new()) } else { (js::string_or_empty(args.get("start")), js::string_or_empty(args.get("end"))) };
    let line = ffmpeg_args(src, out, &start, &end, width_of(args.get("width")), picture)?;
    let timeout = if picture { PICTURE_TIMEOUT } else { MEDIA_TIMEOUT };
    let gone = || {
        let _ = std::fs::remove_file(out);
    };
    match ox.run.program(&exe, &line, &[], ox.stop, timeout) {
        Ok(d) if d.code == Some(0) => Ok(()),
        Ok(d) => {
            gone();
            let lines: Vec<&str> = d.stderr.trim().lines().collect();
            let tail = lines[lines.len().saturating_sub(2)..].join(" ");
            let why: String = tail.chars().take(300).collect();
            Err(format!("FFmpeg couldn't do it (code {}): {}", d.code.map_or("null".into(), |c| c.to_string()), if why.is_empty() { "no reason given".into() } else { why }))
        }
        Err(Cut::Stopped) => {
            gone();
            Err("Stopped.".into())
        }
        Err(Cut::TimedOut) => {
            gone();
            Err(format!("FFmpeg ran past {} minutes, so I stopped it.", timeout.as_secs() / 60))
        }
        Err(Cut::NoStart(e)) => Err(format!("Couldn't start FFmpeg: {e}")),
    }
}

/// PowerShell with System.Drawing (part of Windows). Paths go in as environment values, never inside the script.
const PICTURE_PS: &str = r#"$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$src=$env:BOB_SRC; $out=$env:BOB_OUT; $w=[int]$env:BOB_WIDTH; $q=[int]$env:BOB_QUALITY
$img=[System.Drawing.Image]::FromFile($src)
try {
  if ($img.PropertyIdList -contains 274) { $o=$img.GetPropertyItem(274).Value[0]
    $flip=@{2='RotateNoneFlipX';3='Rotate180FlipNone';4='Rotate180FlipX';5='Rotate90FlipX';6='Rotate90FlipNone';7='Rotate270FlipX';8='Rotate270FlipNone'}[[int]$o]
    if ($flip) { $img.RotateFlip([System.Drawing.RotateFlipType]::$flip) } }
  $nw=$img.Width; $nh=$img.Height
  if ($w -gt 0 -and $w -lt $nw) { $nh=[int][Math]::Round($img.Height*$w/$img.Width); $nw=$w }
  $bmp=New-Object System.Drawing.Bitmap $nw,$nh
  $g=[System.Drawing.Graphics]::FromImage($bmp)
  $ext=[IO.Path]::GetExtension($out).ToLower()
  if ($ext -in '.jpg','.jpeg','.bmp') { $g.Clear([System.Drawing.Color]::White) }
  $g.InterpolationMode=[System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.DrawImage($img,0,0,$nw,$nh); $g.Dispose()
  $fmt=@{'.png'='Png';'.jpg'='Jpeg';'.jpeg'='Jpeg';'.bmp'='Bmp';'.gif'='Gif';'.tif'='Tiff';'.tiff'='Tiff'}[$ext]
  if ($fmt -eq 'Jpeg') {
    $codec=[System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { $_.MimeType -eq 'image/jpeg' }
    $ps=New-Object System.Drawing.Imaging.EncoderParameters 1
    $ps.Param[0]=New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality),([long]$q)
    $bmp.Save($out,$codec,$ps)
  } else { $bmp.Save($out,[System.Drawing.Imaging.ImageFormat]::$fmt) }
  $bmp.Dispose()
  Write-Output "$($nw)x$($nh)"
} finally { $img.Dispose() }"#;

/// pictureJob: with what the system has (sips on a Mac, PowerShell on Windows), else FFmpeg.
pub(crate) fn picture_job(ox: &Ox, src: &str, out: &str, args: &Value) -> Result<(), String> {
    let (a, b) = (ext_of(src), ext_of(out));
    let width = width_of(args.get("width"));
    let fail = |r: Result<Done, Cut>, who: &str, first: bool| -> Result<(), String> {
        match r {
            Ok(d) if d.code == Some(0) => Ok(()),
            Ok(d) => {
                let e = if d.stderr.trim().is_empty() { format!("exit code {}", d.code.map_or("null".into(), |c| c.to_string())) } else { d.stderr.trim().to_string() };
                let line = if first { e.lines().next().unwrap_or("") } else { e.lines().last().unwrap_or("") };
                Err(format!("{who} couldn't convert that picture: {line}"))
            }
            Err(Cut::Stopped) => Err("Stopped.".into()),
            Err(Cut::TimedOut) => Err(format!("{who} couldn't convert that picture: it took longer than a minute.")),
            Err(Cut::NoStart(e)) => Err(format!("{who} couldn't convert that picture: {e}")),
        }
    };
    if ox.os() == "mac" && (BUILTIN_PICTURES.contains(&a.as_str()) || a == "heic" || a == "heif") && BUILTIN_PICTURES.contains(&b.as_str()) {
        return fail(ox.run.program("/usr/bin/sips", &sips_args(src, out, width, 90), &[], ox.stop, PICTURE_TIMEOUT), "macOS", false);
    }
    let builtin = ox.os() == "win" && BUILTIN_PICTURES.contains(&a.as_str()) && BUILTIN_PICTURES.contains(&b.as_str());
    if !builtin {
        if ox.ffmpeg().is_none() {
            return Err(if ox.os() == "win" { FFMPEG_MISSING.into() } else { "Pictures need FFmpeg on this system.".into() });
        }
        return media_job(ox, src, out, args, true);
    }
    let root = ox.cx.m.env("SystemRoot").filter(|s| !s.is_empty()).unwrap_or("C:\\Windows").to_string();
    let ps = format!("{root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let env = vec![("BOB_SRC".to_string(), src.to_string()), ("BOB_OUT".to_string(), out.to_string()), ("BOB_WIDTH".to_string(), width.to_string()), ("BOB_QUALITY".to_string(), "90".to_string())];
    let line: Vec<String> = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", PICTURE_PS].iter().map(|s| s.to_string()).collect();
    fail(ox.run.program(&ps, &line, &env, ox.stop, PICTURE_TIMEOUT), "Windows", true)
}

/// convert_file's run (the plan from its check, done as it was shown; `picked`: the rows ticked on the card).
pub fn run_convert(ox: &Ox, plan: &Plan, args: &Value, picked: Option<&[String]>, made: &mut Vec<String>) -> Result<String, String> {
    off(ox)?;
    let mut saved: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for row in &plan.rows {
        if !row.blocked.is_empty() || picked.is_some_and(|p| !p.contains(&row.id)) {
            continue;
        }
        if ox.stop.load(Ordering::SeqCst) {
            break;
        }
        let r = (|| -> Result<String, String> {
            can_read(ox, Some(&json!(row.from)))?;
            // Something may have taken the name while the card waited.
            let out = can_write(ox, &free_name(Path::new(&row.to), &HashSet::new()))?;
            if let Some(d) = out.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let outs = js::ps(&out);
            match row.route.as_str() {
                "office" => office_job(ox, &json!({ "op": "convert", "src": row.from, "out": outs })).map(|_| ())?,
                "picture" => picture_job(ox, &row.from, &outs, args)?,
                _ => media_job(ox, &row.from, &outs, args, false)?,
            }
            if size_of(&out) == 0 {
                return Err("the new file came out empty".into());
            }
            Ok(outs)
        })();
        match r {
            Ok(o) => saved.push(o),
            Err(e) => failed.push(format!("{} ({e})", base(&row.from))),
        }
    }
    made.extend(saved.iter().take(6).cloned());
    if saved.is_empty() {
        return Ok(format!("Error: nothing was converted. {}", if failed.is_empty() { "Nothing was ticked.".to_string() } else { failed.join("; ") }));
    }
    let mut lines: Vec<String> = saved.iter().map(|p| format!("Saved: {p} ({}).", kb(size_of(Path::new(p))))).collect();
    if !failed.is_empty() {
        lines.push(format!("Not done: {}", failed.join("; ")));
    }
    Ok(lines.join("\n"))
}

/// office_read.
pub fn run_read(ox: &Ox, args: &Value) -> Result<String, String> {
    off(ox)?;
    let src = can_read(ox, args.get("path"))?;
    let srcs = js::ps(&src);
    let ext = ext_of(&srcs);
    if doc_kind_of(&ext).is_none() && ext != "pdf" {
        return Err(format!("I read documents, spreadsheets and presentations with this; a {} isn't one. Try read_file.", kind_name(&ext)));
    }
    let r = office_job(ox, &json!({ "op": "read", "src": srcs, "max": 20000, "sheet": js::string_or_empty(args.get("sheet")), "formulas": args.get("formulas") == Some(&Value::Bool(true)) }))?;
    let info = &r["info"];
    let about = match r["kind"].as_str().unwrap_or("") {
        "calc" => info["sheets"].as_array().into_iter().flatten().map(|s| format!("{} ({})", js::string(s.get("name")), js::string(s.get("area")))).collect::<Vec<_>>().join(", "),
        "writer" => format!("{}{} paragraphs", if js::truthy(info.get("pages")) { format!("{} pages, ", js::string(info.get("pages"))) } else { String::new() }, js::string(info.get("paragraphs"))),
        _ => format!("{} slides", js::string(info.get("slides"))),
    };
    let cut = if js::truthy(r.get("cut")) { format!("\n\n[cut: showed the first 20000 of {} characters]", js::string(r.get("chars"))) } else { String::new() };
    Ok(format!("{}: {about}.\n\n{}{cut}", base(&srcs), js::string(r.get("text"))))
}

/// office_make's run.
pub fn run_make(ox: &Ox, plan: &Plan, made: &mut Vec<String>) -> Result<String, String> {
    off(ox)?;
    let out = can_write(ox, &free_name(Path::new(plan.job["out"].as_str().unwrap_or("")), &HashSet::new()))?;
    if let Some(d) = out.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let outs = js::ps(&out);
    let mut job = plan.job.clone();
    job["out"] = json!(outs);
    let r = office_job(ox, &job)?;
    made.push(outs.clone());
    let bytes = r.get("bytes").and_then(Value::as_f64).filter(|b| *b > 0.0).map_or_else(|| size_of(&out), |b| b as u64);
    Ok(format!("Saved: {outs} ({}).", kb(bytes)))
}

/// tools.js backup with util.js freeName: a copy of the file about to change, in the data folder's backups/<day>/.
fn backup(ox: &Ox, file: &str) -> Result<(), String> {
    let dir = Path::new(&js::string_or_empty(ox.cfg().get("dataDir"))).join("backups").join(ox.today());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = jsre::replace(r"[:\\/]+", "g", file, "_");
    let n = name.chars().count();
    let name: String = name.chars().skip(n.saturating_sub(180)).collect();
    std::fs::copy(file, free_name(&dir.join(name), &HashSet::new())).map(|_| ()).map_err(|e| e.to_string())
}

/// office_edit's run.
pub fn run_edit(ox: &Ox, plan: &Plan, made: &mut Vec<String>) -> Result<String, String> {
    off(ox)?;
    let mut job = plan.job.clone();
    let src = js::string_or_empty(job.get("src"));
    let asked = js::string_or_empty(job.get("out"));
    if !asked.is_empty() {
        job["out"] = json!(js::ps(&can_write(ox, &free_name(Path::new(&asked), &HashSet::new()))?));
    }
    let saved = asked.is_empty();
    if saved {
        backup(ox, &src)?;
    }
    let r = office_job(ox, &job)?;
    let out = if asked.is_empty() { src } else { js::string_or_empty(job.get("out")) };
    made.push(out.clone());
    let done: Vec<String> = r.get("done").and_then(Value::as_array).into_iter().flatten().map(|d| js::string(Some(d))).collect();
    Ok(format!(
        "Saved {out} ({}). Done: {}.{}",
        kb(size_of(Path::new(&out))),
        if done.is_empty() { "nothing to change".to_string() } else { done.join("; ") },
        if saved { " (The original is backed up in the inn.)" } else { "" }
    ))
}

/// The four tools' one-line summaries (hands-office.js summary).
pub fn summary(name: &str, args: &Value) -> Option<String> {
    let bn = |v: Option<&Value>| base(&js::string_or_empty(v));
    Some(match name {
        "convert_file" => format!("convert {} file(s) to {}", list(args.get("paths")).len(), js::string(args.get("to"))),
        "office_read" => format!("read {}", bn(args.get("path"))),
        "office_make" => {
            let kind = js::string_or_empty(args.get("kind"));
            let words = kind_words(&kind).map_or("document", |k| k.0);
            let tail = if js::truthy(args.get("path")) { format!(" {}", bn(args.get("path"))) } else if js::truthy(args.get("name")) { format!(" {}", js::string(args.get("name"))) } else { String::new() };
            format!("new {words}{tail}")
        }
        "office_edit" => format!("change {} ({} change(s))", bn(args.get("path")), list(args.get("changes")).len()),
        _ => return None,
    })
}

/// handsPrompt's Office part.
pub fn prompt_part(env: &Env) -> Built<String> {
    let os = match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    };
    if !hands::hand_on(&env.cfg, "office", os) {
        return Ok(String::new());
    }
    let Some(m) = env.machine.as_ref() else { return unsupported("the Office Hand's line without the computer's details") };
    let mut roots = hands::hands_roots(&Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() });
    roots.push(js::ps(&office_dir(&env.cfg)));
    Ok(format!(" Office: read Word, Excel, PowerPoint or PDF with office_read, not read_file; office_edit after reading. Saves in {}.", roots.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_and_names() {
        assert_eq!(route_for("docx", "pdf"), Ok("office"));
        assert_eq!(route_for("png", "pdf"), Ok("office"));
        assert_eq!(route_for("png", "webp"), Ok("picture"));
        assert_eq!(route_for("mp4", "mp3"), Ok("media"));
        assert_eq!(route_for("jpeg", "jpg"), Err("It's already a JPG picture.".into()));
        assert!(route_for("pdf", "docx").unwrap_err().starts_with("I can't turn a PDF back"));
        assert_eq!(route_for("docx", "mp3"), Err("A text document (Word document) can be turned into: pdf, docx, doc, odt, rtf, txt, html, epub, fodt.".into()));
        assert_eq!(kind_name("zzz"), ".zzz file");
        assert_eq!(ext_of("/a/B.DOCX"), "docx");
    }

    #[test]
    fn ffmpeg_and_sips_lines() {
        let a = ffmpeg_args("in.mp4", "out.mp3", "1:30", "", 0, false).unwrap();
        assert_eq!(a, ["-hide_banner", "-nostdin", "-n", "-loglevel", "error", "-i", "in.mp4", "-ss", "1:30", "-vn", "-c:a", "libmp3lame", "-q:a", "2", "out.mp3"]);
        assert_eq!(ffmpeg_args("a.mp4", "b.mp4", "soon", "", 0, false), Err("\"soon\" isn't a time like 1:30 or 90.".into()));
        let g = ffmpeg_args("a.mp4", "b.gif", "", "", 320, false).unwrap();
        assert!(g.contains(&"fps=12,scale='min(320,iw)':-2:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse".to_string()));
        assert_eq!(sips_args("a.png", "b.jpg", 800, 90), ["-s", "format", "jpeg", "-s", "formatOptions", "90", "--resampleWidth", "800", "a.png", "--out", "b.jpg"]);
    }

    #[test]
    fn sizes_and_changes_in_words() {
        assert_eq!(kb(10), "1 KB");
        assert_eq!(kb(5950), "6 KB");
        assert_eq!(kb(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(say_change(&json!({ "op": "replace", "find": "Hello", "replace": "Hi" })), "Replace \"Hello\" with \"Hi\" everywhere");
        assert_eq!(say_change(&json!({ "op": "set_cells", "cells": { "B2": 42 } })), "Set 1 cell: B2 = 42");
        assert_eq!(say_change(&json!({ "op": "add_slide", "title": "End" })), "Add a slide \"End\" at the end");
    }

    #[test]
    fn free_names_count_up_and_skip_taken() {
        let d = std::env::temp_dir().join(format!("ls-office-free-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("r.pdf"), "x").unwrap();
        let mut taken = HashSet::new();
        taken.insert(js::ps(&d.join("r-2.pdf")).to_lowercase());
        assert_eq!(free_name(&d.join("r.pdf"), &taken), d.join("r-3.pdf"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
