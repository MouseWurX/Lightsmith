// Making things: make_image, make_video, make_music and make_sound (tools.js, brain-making.js makeImage, makeVideo,
// makeSound and paintOwn), the references they paint from (pickRefs, findPicture), and save_to (save-to.js).
//
// Pictures and clips go through Bob's own painter (painter_run.rs: sd-server, with sd-cli as the fallback), music
// through ACE-Step 1.5's own local server, and sound effects through Bob's audio script (data/bob-audio.py) in the
// audio workshop's private Python (audio.js makeAudio). Before any of them starts, the chat brain lets go of the
// graphics card (the engine launcher's unload, handoff.js Gate needCard); it loads again for the next reply.
//
// Not ported (each refuses by name, so nothing quietly does something else): pictures through ComfyUI or Maestro,
// reference pictures from the shelf or attached to the message (the "Send pictures to the brain" work), saving what
// was made as another file type (Save as), and the picture-edit model waiting in the model shop's slots.

use super::{unsupported, Built, Env};
use crate::js::{self, get, truthy};
use crate::painter::{self, Ask};
use crate::painter_run::{self, Way};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Bob's audio script (the same file), written into the audio workshop when a sound effect is made.
const AUDIO_SCRIPT: &str = include_str!("../../data/bob-audio.py");

pub const MAKE_TOOLS: [&str; 4] = ["make_image", "make_video", "make_music", "make_sound"];

/// What a turn has painted (brain-making.js ctx.painted): the last kind, how many calls painted, and whether the chat
/// brain stepped out for it. Read by the quick hand-back (brain-words.js quickHandBack).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Painted {
    pub kind: String,
    pub count: usize,
    pub brain_left: bool,
    /// The copies kept in the type the ask named (ctx.savedAs), named at the top of the tool's answer.
    pub saved_as: Vec<String>,
    /// FFmpeg was needed for that copy and isn't set up: its Set it up card goes under the chat.
    pub want_ffmpeg: bool,
}

/// What making needs from the chat: the settings, the way to the painter's programs, the chat's events, the status
/// line, the card (`free_card` lets go of every brain on it and names them), the Stop button, the clock and a random
/// id (crypto.randomUUID's first characters), and the logbook.
pub struct Mk<'a> {
    pub env: &'a Env,
    pub way: Way<'a>,
    pub emit: &'a dyn Fn(Value),
    pub state: &'a dyn Fn(&str, &str),
    pub free_card: &'a dyn Fn() -> Vec<String>,
    pub stop: &'a AtomicBool,
    pub now: i64,
    pub rand: &'a dyn Fn() -> String,
    pub log: &'a dyn Fn(&str, &str),
    /// The chat the made things belong to (Made by Bob's chat).
    pub session: &'a str,
    /// The turn's own words: a type named in them ("a song as an mp3") is converted after (save-as.js namedType).
    pub turn_text: &'a str,
    pub painted: &'a RefCell<Painted>,
    /// How long withRetry waits before its second try (3 s; tests shorten it).
    pub retry_wait: Duration,
    /// The pictures attached to this message (their shelf entries: ctx.pics).
    pub pics: Vec<Value>,
    /// The message asks to change a picture (ctx.wantsEdit), and the picture from a moment ago it means when none is
    /// attached (ctx.editFrom, by name).
    pub wants_edit: bool,
    pub edit_from: Option<String>,
}

/// What a making tool came to: its answer, or a Set it up card the chat must show (brain-setup-offers.js offerSetup),
/// or the picture-edit card (noEditModel) for the pictures named.
pub enum Made {
    Done(Result<String, String>),
    /// The answer, and a Set it up card to show beside it (FFmpeg for a copy in the type the ask named).
    DoneOffer(Result<String, String>, &'static str),
    Offer(&'static str),
    EditOffer(String),
}

/// tools.js summary for the four tools.
pub fn summary(name: &str, args: &Value) -> String {
    let p = js::slice(&js::string(args.get("prompt")), 80);
    match name {
        "make_image" => format!("image: {p}"),
        "make_video" => format!("video: {p}"),
        "make_music" => format!("music: {p}"),
        _ => format!("sound: {p}"),
    }
}

/// The kind of thing each tool makes, as Made by Bob lists it (save-to.js keepMade).
fn made_kind(name: &str) -> &'static str {
    match name {
        "make_image" => "image",
        "make_video" => "video",
        _ => "audio",
    }
}

/// Runs one of the four tools. save_to is kept after (keepAt).
pub fn run(mk: &Mk, name: &str, args: &Value) -> Built<Made> {
    let since = mk.now - 1000;
    let out = match name {
        "make_image" => make_image(mk, args)?,
        "make_video" => make_video(mk, args)?,
        "make_music" => make_sound(mk, "music", args)?,
        _ => make_sound(mk, "sfx", args)?,
    };
    let Made::Done(out) = out else { return Ok(out) };
    let kind = made_kind(name);
    let out = match out {
        Ok(text) => Ok(with_save_to(mk, args, kind, since, text)?),
        Err(e) => Err(e),
    };
    // brain-tool-runs.js savesInto: the copies kept in the type the ask named (autoSaveAs, at each made thing in
    // emit_made) are named first, so trimming a long answer never cuts them off.
    let (saved, ffmpeg) = {
        let mut p = mk.painted.borrow_mut();
        (std::mem::take(&mut p.saved_as), std::mem::take(&mut p.want_ffmpeg))
    };
    let out = match out {
        Ok(text) if !saved.is_empty() => Ok(js::trim(&format!("Also saved as {}, as asked (the original is kept too). {text}", saved.join(", "))).to_string()),
        o => o,
    };
    Ok(if ffmpeg { Made::DoneOffer(out, "ffmpeg") } else { Made::Done(out) })
}

/// brain-tool-runs.js autoSaveAs: the ask named a file type ("a song as an mp3"), so what was just made is kept in that
/// type as well. A failure is said in the chat and the made thing stays as it is.
fn auto_save_as(mk: &Mk, kind: &str, file: &str) -> Built<()> {
    let to = named_type(mk.turn_text);
    if to.is_empty() || !SAVE_AS.iter().any(|(k, l)| *k == kind && l.contains(&to.as_str())) || ext_of(file) == to {
        return Ok(());
    }
    let office: std::sync::Arc<dyn super::office_hand::OfficeRun> = std::sync::Arc::new(super::office_hand::Real);
    let ox = super::office_hand::Ox::new(mk.env, mk.now, office, mk.stop)?;
    let name = Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match super::save_as::save_as(&ox, &name, &to) {
        Ok(super::save_as::Kept::NeedFfmpeg) => mk.painted.borrow_mut().want_ffmpeg = true,
        Ok(super::save_as::Kept::Done { file, name, url, kind }) => {
            super::file_tools::made_add(mk.env, &file, "save_as", mk.session, mk.now)?;
            (mk.emit)(json!({ "type": "made", "items": [{ "kind": kind, "url": url, "name": name, "path": file }] }));
            mk.painted.borrow_mut().saved_as.push(name);
        }
        Err(e) => (mk.emit)(json!({ "type": "announce", "text": format!("Couldn't save it as {}: {e}", to.to_uppercase()) })),
    }
    Ok(())
}

/// save-to.js withSaveTo for a tool's answer that isn't a made thing (a Set it up card).
pub fn nothing_saved(args: &Value, out: String) -> String {
    if !truthy(args.get("save_to")) {
        return out;
    }
    format!("Error: nothing was made, so nothing was saved to {}.\n{out}", js::string(args.get("save_to")))
}

// ---------------------------------------------------------------- save_to (save-to.js)

const SAVE_AS: &[(&str, &[&str])] = &[("image", &["png", "jpg", "webp", "gif"]), ("video", &["mp4", "webm", "gif"]), ("audio", &["wav", "mp3", "ogg", "flac"]), ("diagram", &["png", "svg", "pdf"])];
const TYPE_WORDS: &[(&str, &str)] = &[("png", "png"), ("jpg", "jpe?g"), ("webp", "webp"), ("gif", "gif"), ("mp4", "mp4"), ("webm", "webm"), ("wav", "wav"), ("mp3", "mp3"), ("ogg", "ogg"), ("flac", "flac"), ("svg", "svg"), ("pdf", "pdf")];

/// save-as.js namedType: the file type the words ask for ("as an mp3", "jpg file"), or "".
pub fn named_type(text: &str) -> String {
    for (ext, w) in TYPE_WORDS {
        let re = format!(r"(?i)\b(?:as|in|into|to|save (?:it|that|this|them) as)\s+(?:an?\s+)?\.?{w}\b|\.?\b{w}\s+(?:file|format|please|version)\b|\b{w}\s+of\b");
        if regex::Regex::new(&re).is_ok_and(|r| r.is_match(text)) {
            return ext.to_string();
        }
    }
    String::new()
}

/// save-to.js whereTo: ~ is the home folder, a bare name goes in the own Documents folder, a path with a folder in it
/// is taken from home, and a folder (or a name with no ending) keeps the made file's name.
pub fn where_to(cfg: &Value, save_to: &str, made_name: &str, home: &str) -> Option<PathBuf> {
    let mut p = js::trim(save_to).to_string();
    if (p.starts_with('"') || p.starts_with('\'')) && !p.is_empty() {
        p.remove(0);
    }
    if p.ends_with('"') || p.ends_with('\'') {
        p.pop();
    }
    if p.is_empty() {
        return None;
    }
    let drive = |s: &str| {
        let b = s.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
    };
    let mut out = if p == "~" || p.starts_with("~/") || p.starts_with("~\\") {
        Path::new(home).join(p[1..].trim_start_matches(['/', '\\']))
    } else if !js::is_abs(&p) && !drive(&p) {
        if p.contains(['/', '\\']) {
            Path::new(home).join(&p)
        } else {
            super::office_hand::office_dir(cfg).join(&p)
        }
    } else {
        PathBuf::from(&p)
    };
    if p.ends_with(['/', '\\']) || out.extension().is_none() {
        out = out.join(made_name);
    }
    Some(js::resolve(&out))
}

fn ext_of(f: &str) -> String {
    let e = Path::new(f).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if e == "jpeg" {
        "jpg".into()
    } else {
        e
    }
}

/// save-to.js withSaveTo: the thing made, then a copy where save_to says (never over another file), with the line
/// that says where it really went first.
fn with_save_to(mk: &Mk, args: &Value, kind: &str, since: i64, out: String) -> Built<String> {
    if !truthy(args.get("save_to")) {
        return Ok(out);
    }
    let asked = js::string(args.get("save_to"));
    let Some(made) = super::file_tools::made_newest(mk.env, kind, since) else {
        return Ok(format!("Error: nothing was made, so nothing was saved to {asked}.\n{out}"));
    };
    let kept = keep_at(mk, &made, &asked)?;
    let line = saved_line(&asked, kept);
    Ok(format!("{line}\n{out}"))
}

/// save-to.js savedLine: the real path, or why not. A taken name gets "-2" and says so.
pub(crate) fn saved_line(asked: &str, kept: Result<Option<String>, String>) -> String {
    match kept {
        Ok(None) => String::new(),
        Ok(Some(p)) => {
            let got = Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let want = Path::new(&asked).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let moved = if got != want && Path::new(&asked).extension().is_some() { format!(" ({want} was taken, so it's {got})") } else { String::new() };
            format!("Saved: {p}{moved}")
        }
        Err(e) => format!("Error: not saved to {asked} ({e}). The file is still in the chat. Tell the user the real reason."),
    }
}

/// save-to.js keepAt: one made file copied to save_to, through the same "may it be saved here?" rule as the Office
/// Hand (canWrite). Ok(None) when save_to is empty.
fn keep_at(mk: &Mk, made: &str, save_to: &str) -> Built<Result<Option<String>, String>> {
    keep_at_with(mk.env, mk.now, mk.stop, made, save_to)
}

/// keepAt for any caller (the save_as tool too): a different ending is converted with Save as first.
pub(crate) fn keep_at_with(env: &Env, now: i64, stop: &AtomicBool, made: &str, save_to: &str) -> Built<Result<Option<String>, String>> {
    if !Path::new(made).exists() {
        return Ok(Err("the file I made isn't there any more".into()));
    }
    let name = Path::new(made).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(dest) = where_to(&env.cfg, save_to, &name, &env.home_dir) else { return Ok(Ok(None)) };
    let office: std::sync::Arc<dyn super::office_hand::OfficeRun> = std::sync::Arc::new(super::office_hand::Real);
    let ox = super::office_hand::Ox::new(env, now, office, stop)?;
    let (want, have) = (ext_of(&js::ps(&dest)), ext_of(made));
    let mut src = made.to_string();
    if !want.is_empty() && want != have {
        match super::save_as::save_as(&ox, &name, &want) {
            Ok(super::save_as::Kept::Done { file, .. }) => src = file,
            Ok(super::save_as::Kept::NeedFfmpeg) => return Ok(Err(format!("turning it into .{want} needs FFmpeg (Settings, Hands, Office)"))),
            Err(e) => return Ok(Err(e)),
        }
    }
    let made = src.as_str();
    let dest = match super::office_hand::can_write(&ox, &super::office_hand::free_name(&dest, &Default::default())) {
        Ok(d) => d,
        Err(e) => return Ok(Err(e)),
    };
    if let Some(dir) = dest.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let copied = std::fs::OpenOptions::new().write(true).create_new(true).open(&dest).and_then(|mut f| std::io::copy(&mut std::fs::File::open(made)?, &mut f));
    Ok(match copied {
        Ok(_) => Ok(Some(js::ps(&dest))),
        Err(e) => Err(e.to_string()),
    })
}

// ---------------------------------------------------------------- references (brain-making.js pickRefs, findPicture)

/// A picture to paint from: its name, where it is, and whether Bob painted it (or it came from the user's folders).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ref {
    pub name: String,
    pub path: String,
    /// A picture Lightsmith painted (edited as it is, keeping its shape).
    pub painted: bool,
    /// A picture attached in the chat (kind "chat" on the shelf): edited the same way.
    pub chat: bool,
    /// What the eyes brain saw in it (the shelf's `seen`), added to a new picture's prompt (withLooks).
    pub seen: String,
}

/// A shelf entry as a reference (refs.js find, with pathOf).
pub fn shelf_entry(env: &Env, r: &Value) -> Ref {
    Ref { name: js::string(r.get("name")), path: js::ps(&crate::refs::path_of(&env.home.inn_dir, r)), painted: false, chat: r.get("kind").and_then(Value::as_str) == Some("chat"), seen: js::string_or_empty(r.get("seen")) }
}

/// refs.js find on the reference shelf.
fn shelf_ref(env: &Env, name: &str) -> Built<Option<Ref>> {
    Ok(crate::refs::find(&env.home.inn_dir, name).map(|r| shelf_entry(env, &r)))
}

/// brain-making.js withLooks: the look of each reference, in words, added to the prompt.
fn with_looks(prompt: &str, refs: &[Ref]) -> String {
    let looks: Vec<String> = refs.iter().filter(|r| !r.seen.is_empty()).map(|r| format!("{}: {}", r.name, r.seen)).collect();
    if looks.is_empty() {
        prompt.to_string()
    } else {
        js::slice(&format!("{prompt}\n\nReference look: {}", looks.join(" ")), 2000)
    }
}

/// brain-making.js findPicture: "last" (the newest picture made), a painted file by name, a shelf name, or (with "Let
/// Bob paint from a picture file" on) the full path of a picture in the folders he may read.
pub fn find_picture(env: &Env, name: &str) -> Built<Result<Option<Ref>, String>> {
    let mut n = js::trim(name).to_string();
    if n.starts_with(['"', '\'']) {
        n.remove(0);
    }
    if n.ends_with(['"', '\'']) {
        n.pop();
    }
    if regex::Regex::new(r"(?i)^(the )?(last|latest|newest|previous)( (picture|image|one|painting|pic))?$").unwrap().is_match(&n) {
        return Ok(Ok(super::file_tools::made_newest(env, "image", i64::MIN).map(|p| Ref { name: Path::new(&p).file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default(), path: p, painted: true, ..Default::default() })));
    }
    let base = n.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string();
    let pic = regex::Regex::new(r"(?i)\.(png|jpe?g|webp)$").unwrap();
    if pic.is_match(&base) {
        let file = find_output(env, &base);
        if file.exists() {
            return Ok(Ok(Some(Ref { name: base, path: js::ps(&file), painted: true, ..Default::default() })));
        }
    }
    if let Some(r) = shelf_ref(env, &n)? {
        return Ok(Ok(Some(r)));
    }
    if super::self_help::tool_on(&env.cfg, "pictureFromFile") && js::is_abs(&n) && pic.is_match(&n) {
        let file = js::resolve(Path::new(&n));
        let roots = super::run_tools::readable_roots(env)?;
        if !roots.iter().any(|r| file.starts_with(js::resolve(r))) {
            let list: Vec<String> = roots.iter().map(|r| js::ps(r)).collect();
            return Ok(Err(format!("I'm not allowed to read {}. Allowed: {}.", js::ps(&file), if list.is_empty() { "no folders yet".into() } else { list.join("; ") })));
        }
        if super::run_tools::is_sensitive(env, &file)? {
            return Ok(Err("That file is private, so it stays off-limits to me.".into()));
        }
        if file.exists() {
            return Ok(Ok(Some(Ref { name: file.file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default(), path: js::ps(&file), painted: true, ..Default::default() })));
        }
    }
    Ok(Ok(None))
}

/// config.js findOutput: the first of Bob's output folders that has a file of that name, else the painter's folder.
fn find_output(env: &Env, base: &str) -> PathBuf {
    let cfg = &env.cfg;
    let mut dirs: Vec<Value> = ["painterDir", "defaultPainterDir", "saveDir"].iter().map(|k| cfg.get(*k).cloned().unwrap_or(Value::Null)).collect();
    dirs.extend(cfg.get("saveDirsUsed").and_then(Value::as_array).cloned().unwrap_or_default());
    for d in dirs.iter().filter_map(Value::as_str).filter(|d| !d.trim().is_empty()) {
        let f = Path::new(d.trim()).join(base);
        if f.exists() {
            return f;
        }
    }
    Path::new(&js::string_or_empty(cfg.get("painterDir"))).join(base)
}

/// brain-making.js pickRefs: at most four names (a list, or names split at commas), each found or an error the brain
/// can fix.
pub fn pick_refs(env: &Env, reference: Option<&Value>) -> Built<Result<Vec<Ref>, String>> {
    let names: Vec<String> = js::concat_list(reference)
        .iter()
        .filter(|v| !v.is_null())
        .flat_map(|x| regex::Regex::new(r"\s*[,;]\s*").unwrap().split(&js::string(Some(x))).map(str::to_string).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        .take(4)
        .collect();
    let mut out = Vec::new();
    for n in names {
        match find_picture(env, &n)? {
            Ok(Some(r)) => out.push(r),
            Ok(None) => {
                let shelf: Vec<String> = crate::refs::shelf_list(&env.home.inn_dir).iter().filter(|r| r.get("kind").and_then(Value::as_str) != Some("chat")).map(|r| js::string(r.get("name"))).collect();
                let shelf = if shelf.is_empty() { "nothing yet".to_string() } else { shelf.join(", ") };
                return Ok(Err(format!("There's no reference called \"{n}\". Use \"last\" for the newest picture you made, a painted file name, or a name on the shelf: {shelf}.")));
            }
            Err(e) => return Ok(Err(e)),
        }
    }
    Ok(Ok(out))
}

/// imageinfo.js sizeLike: a painting size with the picture's own shape, about one megapixel, in steps of 16.
pub fn size_like(width: u32, height: u32) -> Option<(f64, f64)> {
    if width == 0 || height == 0 {
        return None;
    }
    let (w, h) = (f64::from(width), f64::from(height));
    let mut s = (1024.0 * 1024.0 / (w * h)).sqrt();
    if s > 0.9 && s < 1.12 {
        s = 1.0;
    }
    let r16 = |n: f64| (js::round(n * s / 16.0) * 16.0).clamp(256.0, 2048.0);
    Some((r16(w), r16(h)))
}

/// brain-making.js editSize: the picture's own shape unless another size was asked for (1024 x 1024 is the default the
/// brain copies from the tool's words, so it counts as not asked).
fn edit_size(r: &Ref, width: Option<f64>, height: Option<f64>) -> (Option<f64>, Option<f64>) {
    let asked = |v: Option<f64>| v.is_some_and(|x| x != 0.0 && !x.is_nan());
    if (asked(width) || asked(height)) && !(width == Some(1024.0) && height == Some(1024.0)) {
        return (width, height);
    }
    match crate::refs::image_info_of(Path::new(&r.path)).and_then(|(w, h, _)| size_like(w, h)) {
        Some((w, h)) => (Some(w), Some(h)),
        None => (width, height),
    }
}

/// brain-words.js editPrompt: an edit says what to change, then to keep the rest as it is.
pub fn edit_prompt(prompt: &str) -> String {
    let p = js::trim(prompt).to_string();
    if regex::Regex::new(r"(?i)\bkeep\b|\bunchanged\b").unwrap().is_match(&p) {
        return p;
    }
    let dot = if regex::Regex::new(r"[.!?]$").unwrap().is_match(&p) { "" } else { "." };
    format!("{p}{dot} Keep everything else exactly as it is: faces and who people are, expressions, pose, lighting, background and framing.")
}

// ---------------------------------------------------------------- pictures and clips

fn num_arg(args: &Value, k: &str) -> Option<f64> {
    args.get(k).filter(|v| truthy(Some(v))).map(|v| js::number(Some(v)))
}

/// capabilities.js sdcppReady for one kind (the painter's program and every model file set for it are there).
fn sdcpp_ready(cfg: &Value, kind: &str) -> bool {
    let sd = js::at(cfg, &["painter", "sdcpp"]).cloned().unwrap_or(json!({}));
    let Some(spec) = sd.get(kind).filter(|v| truthy(Some(v))) else { return false };
    let exists = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|p| !p.is_empty() && Path::new(p).exists());
    if !exists(get(&sd, "exe")) {
        return false;
    }
    let files: Vec<&Value> = ["diffusionModel", "model", "vae", "llm", "llmVision", "t5xxl", "clipL", "audioVae", "embeddingsConnectors"].iter().filter_map(|k| get(spec, k)).filter(|v| truthy(Some(v))).collect();
    !files.is_empty() && files.iter().all(|f| exists(Some(f)))
}

/// tools.js make_image run, through brain-making.js makeImage.
fn make_image(mk: &Mk, args: &Value) -> Built<Made> {
    let cfg = &mk.env.cfg;
    let mut refs = match pick_refs(mk.env, args.get("reference"))? {
        Ok(r) => r,
        Err(e) => return Ok(Made::Done(Err(e))),
    };
    let prompt = js::string(args.get("prompt"));
    let mut mode = args.get("mode").and_then(Value::as_str).unwrap_or("");
    // 1.5.94: the user asked to change a picture but the brain named none (or asked for a new one): use that picture.
    // A new picture only when the user's own words asked for one, never because a small brain forgot.
    if refs.is_empty() && mk.wants_edit {
        let from: Vec<Ref> = if !mk.pics.is_empty() {
            mk.pics.iter().map(|r| shelf_entry(mk.env, r)).collect()
        } else {
            match mk.edit_from.as_deref().map(|n| find_picture(mk.env, n)).transpose()? {
                Some(Ok(Some(r))) => vec![r],
                _ => Vec::new(),
            }
        };
        if !from.is_empty() {
            refs = from;
            if mode == "new" {
                mode = "";
            }
            (mk.log)("image", &format!("edit meant: using {}", refs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
    // A picture is attached but none was named: never paint something new by mistake when an edit was meant.
    if refs.is_empty() && !mk.pics.is_empty() && mode != "new" {
        let names: Vec<String> = mk.pics.iter().map(|r| format!("\"{}\"", js::string(r.get("name")))).collect();
        return Ok(Made::Done(Ok(format!("Didn't paint yet. A picture is attached to this message ({0}). To change or restyle it, call make_image again with reference [{0}] and a short instruction saying only what to change. To paint something new instead, call it with mode \"new\".", names.join(", ")))));
    }
    let (width, height) = (num_arg(args, "width"), num_arg(args, "height"));
    if let Some(first) = refs.first() {
        let can_edits = sdcpp_ready(cfg, "edit");
        let files: Vec<String> = refs.iter().map(|r| r.path.clone()).collect();
        // Editing a picture Bob made keeps its shape, and the instruction goes as it is, with a line to keep the rest.
        let editing = first.painted || first.chat;
        let (w, h) = if editing || mode == "start_from" { edit_size(first, width, height) } else { (width, height) };
        if can_edits && mode != "start_from" {
            let ask = Ask { prompt: if editing { edit_prompt(&prompt) } else { with_looks(&prompt, &refs) }, width: w, height: h, refs: files, ..Default::default() };
            return paint_own(mk, "edit", &ask);
        }
        if !can_edits && mode != "start_from" {
            let names: Vec<String> = refs.iter().map(|r| format!("\"{}\"", r.name)).collect();
            return Ok(Made::EditOffer(names.join(", ")));
        }
        if !painter::painting_available(cfg, "image") {
            return Ok(Made::Offer("pictures"));
        }
        let strength = match args.get("strength").filter(|v| !v.is_null()) {
            Some(v) => v.clone(),
            None => json!(if mode == "start_from" { 0.6 } else { 0.75 }),
        };
        let ask = Ask { prompt: with_looks(&prompt, &refs), width: w, height: h, image: Some(files[0].clone()), strength: Some(strength), ..Default::default() };
        let out = paint_own(mk, "image", &ask)?;
        return Ok(match out {
            Made::Done(Ok(t)) if !can_edits => Made::Done(Ok(format!("{t} (Reworked from {} without a picture-edit model, so the look can drift.)", first.name))),
            o => o,
        });
    }
    let maestro = |k: &str| js::at(cfg, &["maestro", "enabled"]).is_some_and(|v| truthy(Some(v))) && js::at(cfg, &["maestro", k]).is_some_and(|v| truthy(Some(v)));
    if maestro("image") && js::at(cfg, &["painter", "engine"]).and_then(Value::as_str) == Some("maestro") {
        return unsupported("pictures through Maestro (maestro.js maestroMake)");
    }
    if painter::painting_available(cfg, "image") {
        return paint_own(mk, "image", &Ask { prompt, width, height, ..Default::default() });
    }
    let comfy = cfg.get("comfy").cloned().unwrap_or(json!({}));
    let wf = js::string_or_empty(get(&comfy, "workflowFile"));
    if !truthy(get(&comfy, "url")) || wf.is_empty() || !Path::new(&wf).exists() {
        return Ok(Made::Offer("pictures"));
    }
    unsupported("pictures through a ComfyUI workflow (comfy.workflowFile)")
}

/// tools.js make_video run, through brain-making.js makeVideo.
fn make_video(mk: &Mk, args: &Value) -> Built<Made> {
    let cfg = &mk.env.cfg;
    let refs = match pick_refs(mk.env, args.get("reference"))? {
        Ok(r) => r,
        Err(e) => return Ok(Made::Done(Err(e))),
    };
    if js::at(cfg, &["maestro", "enabled"]).is_some_and(|v| truthy(Some(v))) && js::at(cfg, &["maestro", "video"]).is_some_and(|v| truthy(Some(v))) {
        return unsupported("clips through Maestro (maestro.js maestroMake)");
    }
    if !painter::painting_available(cfg, "video") {
        return Ok(Made::Offer("video"));
    }
    let mut ask = Ask { prompt: js::string(args.get("prompt")), width: num_arg(args, "width"), height: num_arg(args, "height"), seconds: num_arg(args, "seconds"), ..Default::default() };
    // The first reference becomes the opening frame; the clip moves on from there.
    if let Some(first) = refs.first() {
        ask.prompt = with_looks(&ask.prompt, &refs);
        ask.image = Some(first.path.clone());
    }
    paint_own(mk, "video", &ask)
}

/// sessions.js gaming: Gaming keeps the card for games, so the painter and the audio workshop don't start.
fn gaming_refusal(cfg: &Value) -> Option<String> {
    (cfg.get("session").and_then(Value::as_str) == Some("light")).then(|| "Gaming is on, so the graphics card is kept free for the game. Tell the user it will be made after they switch the session to Normal; don't try again now.".to_string())
}

/// brain-making.js paintOwn: the card freed, then the painter, its file checked, and once more if it failed.
fn paint_own(mk: &Mk, kind: &str, ask: &Ask) -> Built<Made> {
    let cfg = &mk.env.cfg;
    let video = kind == "video";
    if kind == "edit" && !truthy(js::at(cfg, &["painter", "sdcpp", "exe"])) {
        return Ok(Made::Done(Err("The painter (stable-diffusion.cpp) isn't installed yet.".into())));
    }
    (mk.emit)(json!({ "type": "announce", "text": if video { "Freeing the graphics card so the clip can be made. Video is slow: give it several minutes." } else { "Freeing the graphics card so the picture can be made. It takes about half a minute." } }));
    if let Some(why) = gaming_refusal(cfg) {
        return Ok(Made::Done(Err(why)));
    }
    let unloaded = (mk.free_card)();
    (mk.state)("painting", if video { "Filming" } else { "Painting" });
    (mk.log)(kind, &format!("unloaded {}; painting with the picture engine", if unloaded.is_empty() { "nothing".to_string() } else { unloaded.join(", ") }));
    let spec = js::at(cfg, &["painter", "sdcpp", kind]).cloned().unwrap_or(Value::Null);
    let want = painter::steps_for(&spec, kind);
    (mk.state)("painting", "Loading the picture engine");
    let progress = |n: f64, total: f64| {
        if total != want || n < 1.0 {
            return;
        }
        (mk.state)("painting", &format!("{} {}/{}", if video { "Filming" } else { "Painting" }, js::num_text(n.min(total)), js::num_text(total)));
    };
    let day = super::run_tools::ymd(mk.now);
    let mut made = None;
    let mut last = String::new();
    for attempt in 0..2 {
        if mk.stop.load(Ordering::SeqCst) {
            return Ok(Made::Done(Err("Stopped.".into())));
        }
        let id = (mk.rand)();
        let seed = u32::from_str_radix(&js::slice(&(mk.rand)(), 7), 16).unwrap_or(1) & 0x7fff_ffff;
        match painter_run::paint(mk.way, cfg, kind, ask, &day, &id, seed, mk.stop, &progress, &|m| (mk.log)("painter", m)) {
            Ok(p) => {
                made = Some(p);
                break;
            }
            Err(e) => {
                if e == "Stopped." || mk.stop.load(Ordering::SeqCst) || attempt == 1 {
                    return Ok(Made::Done(Err(e)));
                }
                (mk.log)("handoff", &format!("painting failed ({}); trying once more", js::slice(&e, 120)));
                (mk.emit)(json!({ "type": "announce", "text": format!("Making the {} didn't work. Trying once more.", if video { "clip" } else { "picture" }) }));
                last = e;
                std::thread::sleep(mk.retry_wait);
            }
        }
    }
    let Some(p) = made else { return Ok(Made::Done(Err(last))) };
    let file = js::ps(&p.file);
    let ty = if video { "video" } else { "image" };
    emit_made(mk, json!({ "type": ty, "url": format!("/images/{}", crate::files::encode_uri_component(&p.name)), "file": file }))?;
    {
        let mut pt = mk.painted.borrow_mut();
        pt.kind = kind.to_string();
        pt.count += 1;
        pt.brain_left = pt.brain_left || !unloaded.is_empty();
    }
    (mk.state)("thinking", "");
    Ok(Made::Done(Ok(format!("{}, saved as {file}. The user can see it in the chat.", if video { "Made a clip" } else { "Painted a picture" }))))
}

/// brain-run-on.js emitMade: a picture, clip or sound goes on the Made by Bob list as it is announced.
fn emit_made(mk: &Mk, ev: Value) -> Built<()> {
    if let Some(f) = ev.get("file").and_then(Value::as_str).filter(|f| !f.is_empty()) {
        let song = ev.get("song").cloned();
        let tool = ev["type"].as_str().unwrap_or("");
        super::file_tools::made_add_with(mk.env, f, tool, mk.session, mk.now, song)?;
    }
    let file = ev.get("file").and_then(Value::as_str).filter(|f| !f.is_empty()).map(str::to_string);
    let kind = ev["type"].as_str().unwrap_or("").to_string();
    (mk.emit)(ev);
    if let Some(f) = file.filter(|_| ["image", "video", "audio"].contains(&kind.as_str())) {
        auto_save_as(mk, &kind, &f)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- music and sound effects (audio.js)

const ACE_PORT: u16 = 8001;
pub const ACE_MODELS_ID: &str = "ace-step-music";

fn agent_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(cfg.get("agentDir")))
}
fn workshop_dir(cfg: &Value) -> PathBuf {
    agent_dir(cfg).join("audio-workshop")
}
fn ace_dir(cfg: &Value) -> PathBuf {
    workshop_dir(cfg).join("ace-step-1.5")
}
fn ace_models_dir(cfg: &Value) -> PathBuf {
    match js::at(cfg, &["audio", "aceModelsDir"]).filter(|v| truthy(Some(v))) {
        Some(d) => PathBuf::from(js::string(Some(d))),
        None => ace_dir(cfg).join("checkpoints"),
    }
}

/// audio.js aceMissingFiles: the music models' files that aren't here at their pinned size (the small code and config
/// files only have to be there).
pub fn ace_missing(cfg: &Value) -> (Vec<Value>, Option<Value>) {
    let entry = crate::catalog::current(cfg)["models"].as_array().and_then(|l| l.iter().find(|m| m["id"] == ACE_MODELS_ID).cloned());
    let Some(e) = entry.clone() else { return (vec![], None) };
    let root = ace_models_dir(cfg);
    let missing = e["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| {
            let size = std::fs::metadata(root.join(js::string(f.get("path")))).map(|m| m.len() as f64).ok();
            match size {
                None => true,
                Some(s) => !(if f["sizeOnly"] == true { s > 0.0 } else { s == js::number(f.get("bytes")) }),
            }
        })
        .cloned()
        .collect();
    (missing, entry)
}

/// The size of what is left, in GB to one place (at least 0.1).
fn gb_left(missing: &[Value]) -> f64 {
    let bytes: f64 = missing.iter().map(|f| js::number(f.get("bytes")).max(0.0)).sum();
    (js::round(bytes / 1e8) / 10.0).max(0.1)
}

/// audio.js songTitle: the title given, else the first few style words, else the first words of what it sounds like.
pub fn song_title(title: &str, prompt: &str, kind: &str) -> String {
    let clean = |s: &str| {
        let s: String = s.chars().map(|c| if (c as u32) < 0x20 || c == '"' || c == '<' || c == '>' { ' ' } else { c }).collect();
        s.split(js::is_js_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
    };
    let t = clean(title);
    if !t.is_empty() {
        return js::slice(&t, 60);
    }
    let p = clean(prompt);
    if p.is_empty() {
        return if kind == "music" { "Untitled song".into() } else { "Sound effect".into() };
    }
    let words = if kind == "music" {
        regex::Regex::new(r"\s*,\s*").unwrap().split(&p).filter(|w| !w.is_empty()).take(3).collect::<Vec<_>>().join(", ")
    } else {
        p.split(' ').take(7).collect::<Vec<_>>().join(" ")
    };
    let short = if js::len16(&words) > 60 { format!("{}…", regex::Regex::new(r"\s+\S*$").unwrap().replace(&js::slice(&words, 57), "")) } else { words };
    let mut c = short.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => short,
    }
}

/// audio.js songFileName: 2026-11-03-rainy-day-lofi-1a2b3c4d.wav. Letters with accents lose them where they are
/// Latin (Node's NFKD); other letters drop out, as in Node.
pub fn song_file_name(title: &str, day: &str, id: &str) -> String {
    let plain: String = title.chars().map(fold_accent).collect::<String>().to_lowercase();
    let slug = regex::Regex::new(r"[^a-z0-9]+").unwrap().replace_all(&plain, "-").to_string();
    let slug = slug.trim_matches('-');
    let slug = js::slice(slug, 40);
    let slug = slug.trim_end_matches('-');
    format!("{day}-{}{}.wav", if slug.is_empty() { String::new() } else { format!("{slug}-") }, js::slice(id, 8))
}

/// The plain letter under a Latin letter with an accent (what NFKD and dropping the marks give), else the letter.
fn fold_accent(c: char) -> char {
    const FROM: &str = "àáâãäåèéêëìíîïòóôõöùúûüýÿñçÀÁÂÃÄÅÈÉÊËÌÍÎÏÒÓÔÕÖÙÚÛÜÝÑÇ";
    const TO: &str = "aaaaaaeeeeiiiiooooouuuuyyncAAAAAAEEEEIIIIOOOOOUUUUYNC";
    match FROM.chars().position(|x| x == c) {
        Some(i) => TO.chars().nth(i).unwrap_or(c),
        None => c,
    }
}

/// audio.js audioReady through setup.rs, with the computer's details.
fn audio_ready(env: &Env) -> (bool, bool) {
    match env.machine.as_ref() {
        Some(m) => crate::setup::audio_ready(&env.cfg, m),
        None => {
            let a = &env.cfg["audio"];
            (truthy(get(a, "aceUrl")) || truthy(get(a, "python")), truthy(get(a, "python")))
        }
    }
}

/// tools.js make_music and make_sound run, through brain-making.js makeSound.
fn make_sound(mk: &Mk, kind: &str, args: &Value) -> Built<Made> {
    let cfg = &mk.env.cfg;
    let music = kind == "music";
    let ace_url = js::at(cfg, &["audio", "aceUrl"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)));
    let (can_music, can_sfx) = audio_ready(mk.env);
    if ace_url.is_none() && !(if music { can_music } else { can_sfx }) {
        return Ok(Made::Offer(if music { "music" } else { "sfx" }));
    }
    if music && ace_url.is_none() {
        let (missing, entry) = ace_missing(cfg);
        if !missing.is_empty() {
            let left = gb_left(&missing);
            let name = entry.as_ref().and_then(|e| e["name"].as_str()).unwrap_or("ACE-Step 1.5 music models").to_string();
            (mk.emit)(json!({ "type": "offer-download", "jobId": null, "id": ACE_MODELS_ID, "name": name, "sizeGB": left, "why": "music" }));
            return Ok(Made::Done(Err(format!("The music models aren't all on this PC yet (about {} GB left to download, first time only). Nothing was downloaded. A \"Download the music models\" button is now under this chat: tell the user to press it if they want music. The song then waits in Tasks and is made by itself when the download is done, so they don't need to ask again. Say it once, plainly, and don't call make_music again now.", js::num_text(left)))));
        }
    }
    (mk.emit)(json!({ "type": "announce", "text": if music { "Stepping out of the GPU so the audio workshop can compose. Music takes a few minutes." } else { "Stepping out of the GPU for a sound effect. About a minute; the first time, it also fetches the model." } }));
    if let Some(why) = gaming_refusal(cfg) {
        return Ok(Made::Done(Err(why)));
    }
    let unloaded = (mk.free_card)();
    let doing = if music { "Composing" } else { "Making a sound" };
    (mk.state)("painting", doing);
    (mk.log)(kind, &format!("unloaded {}; audio workshop", if unloaded.is_empty() { "nothing".to_string() } else { unloaded.join(", ") }));
    let progress = |n: f64, total: f64| (mk.state)("painting", &format!("{doing} {}%", js::num_text(js::round(100.0 * n / total))));
    let prompt = js::string(args.get("prompt"));
    let lyrics = if truthy(args.get("lyrics")) { js::string(args.get("lyrics")) } else { String::new() };
    let title = song_title(&js::string_or_empty(args.get("title")), &prompt, kind);
    let made = make_audio(mk, kind, &prompt, &lyrics, num_arg(args, "seconds"), &title, ace_url.as_deref(), &progress);
    let (file, name) = match made {
        Ok(x) => x,
        Err(e) => return Ok(Made::Done(Err(e))),
    };
    let mut song = json!({ "title": title, "style": js::slice(&prompt, 200), "sound": if music { "music" } else { "sfx" } });
    if music && !lyrics.is_empty() {
        song["lyrics"] = json!(js::slice(&lyrics, 4000));
    }
    emit_made(mk, json!({ "type": "audio", "url": format!("/images/{}", crate::files::encode_uri_component(&name)), "file": file, "song": song }))?;
    (mk.state)("thinking", "");
    let what = if music { format!("Made the song \"{title}\"") } else { format!("Made the sound \"{title}\"") };
    Ok(Made::Done(Ok(format!("{what} and saved it as a .wav file: {file}. It is kept on the PC: the user can play it in the chat, find it in Made by Bob (left menu, Sounds), or open that file. Tell the user where it was saved."))))
}

/// audio.js makeAudio: (file, name).
#[allow(clippy::too_many_arguments)]
fn make_audio(mk: &Mk, kind: &str, prompt: &str, lyrics: &str, seconds: Option<f64>, title: &str, ace_url: Option<&str>, progress: &dyn Fn(f64, f64)) -> Result<(String, String), String> {
    let cfg = &mk.env.cfg;
    let music = kind == "music";
    let (can_music, can_sfx) = audio_ready(mk.env);
    if !(if music { can_music } else { can_sfx }) {
        return Err(if music { "Music isn't set up yet. Get the audio tools in Settings (left menu), Engines." } else { "Sound effects aren't set up yet. Get the audio tools in Settings (left menu), Engines." }.into());
    }
    let dir = PathBuf::from(js::string_or_empty(cfg.get("painterDir")));
    let _ = std::fs::create_dir_all(&dir);
    let name = song_file_name(title, &super::run_tools::ymd(mk.now), &(mk.rand)());
    let out = dir.join(&name);
    let secs = seconds.filter(|s| *s != 0.0 && !s.is_nan()).unwrap_or(if music { 30.0 } else { 5.0 }).max(1.0).min(if music { 240.0 } else { 20.0 });
    let job = json!({ "kind": kind, "prompt": js::slice(prompt, 1000), "lyrics": js::slice(lyrics, 4000), "seconds": js::num(secs), "out": js::ps(&out) });
    if music {
        if ace_url.is_none() {
            let (missing, entry) = ace_missing(cfg);
            if !missing.is_empty() {
                let name = entry.as_ref().and_then(|e| e["name"].as_str()).unwrap_or("ACE-Step 1.5 music models").to_string();
                return Err(format!("The music models aren't all downloaded yet (about {} GB left, first time only). Nothing was downloaded. Ask the user if they want them: they can say yes in the chat, or click Get on \"{name}\" in Settings (left menu), Get models, Music. Then ask for the song again.", js::num_text(gb_left(&missing))));
            }
            // ACE-Step's own half-finished downloads are only clutter once every file checks out.
            let _ = std::fs::remove_dir_all(ace_models_dir(cfg).join(".cache").join("huggingface"));
        }
        return make_music(mk, &job, &out, ace_url, progress).map(|f| (f, name));
    }
    // Sound effects: Bob's audio script in the workshop's private Python, one JSON job on its input.
    let script = match js::at(cfg, &["audio", "script"]).filter(|v| truthy(Some(v))) {
        Some(s) => js::string(Some(s)),
        None => {
            let f = workshop_dir(cfg).join("bob-audio.py");
            if std::fs::read_to_string(&f).ok().as_deref() != Some(AUDIO_SCRIPT) {
                let _ = std::fs::create_dir_all(workshop_dir(cfg));
                let _ = std::fs::write(&f, AUDIO_SCRIPT);
            }
            js::ps(&f)
        }
    };
    let python = match js::at(cfg, &["audio", "python"]).filter(|v| truthy(Some(v))) {
        Some(p) => js::string(Some(p)),
        None => match mk.env.machine.as_ref() {
            Some(m) => js::ps(&crate::setup::venv_python(m, &workshop_dir(cfg).join("venv"))),
            None => return Err("Sound effects aren't set up yet. Get the audio tools in Settings (left menu), Engines.".into()),
        },
    };
    let mut env = mk.way.env.clone();
    env.insert("HF_HOME".into(), js::ps(&models_dir(cfg).join("audio")));
    env.insert("PYTHONUNBUFFERED".into(), "1".into());
    let input = serde_json::to_vec(&job).unwrap_or_default();
    let cut = crate::outside::Cut::new();
    let done_flag = AtomicBool::new(false);
    let made = RefCell::new(None::<String>);
    let ran = std::thread::scope(|sc| {
        sc.spawn(|| {
            let until = Instant::now() + Duration::from_secs(600);
            while !done_flag.load(Ordering::SeqCst) {
                if mk.stop.load(Ordering::SeqCst) || Instant::now() > until {
                    cut.cut();
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let run = crate::runner::StreamRun { cwd: None, env: &env, input: &input, cut: &cut, keep: 3000 };
        let mut buf = String::new();
        let r = mk.way.outside.stream(&python, &[script.clone()], &run, &mut |t| {
            buf.push_str(t);
            while let Some(i) = buf.find('\n') {
                let line: String = buf.drain(..=i).collect();
                let line = line.trim_end_matches(['\r', '\n']);
                if let Some(c) = regex::Regex::new(r"^PROGRESS (\d+)/(\d+)").unwrap().captures(line) {
                    progress(c[1].parse().unwrap_or(0.0), c[2].parse().unwrap_or(1.0));
                }
                if let Some(d) = line.strip_prefix("DONE ") {
                    *made.borrow_mut() = Some(js::trim(d).to_string());
                }
            }
        });
        if let Some(d) = buf.lines().find_map(|l| l.strip_prefix("DONE ")) {
            *made.borrow_mut() = Some(js::trim(d).to_string());
        }
        done_flag.store(true, Ordering::SeqCst);
        r
    });
    let ran = ran.map_err(|e| format!("Couldn't start the audio workshop ({e})."))?;
    if mk.stop.load(Ordering::SeqCst) {
        return Err("Stopped.".into());
    }
    let made = made.into_inner();
    match made {
        Some(f) if ran.code == Some(0) && Path::new(&f).exists() => {
            let n = Path::new(&f).file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
            Ok((f, n))
        }
        _ => Err(format!("The audio workshop failed (code {}): {}", ran.code.map_or("null".into(), |c| c.to_string()), crate::runner::tail(&ran.tail, 400))),
    }
}

fn models_dir(cfg: &Value) -> PathBuf {
    match cfg.get("bobModelsDir").filter(|v| truthy(Some(v))) {
        Some(d) => PathBuf::from(js::string(Some(d))),
        None => agent_dir(cfg).join("models"),
    }
}

/// "127.0.0.1:port" for an address on this computer; None for anything else (never asked).
fn local_addr(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let (name, port) = match host.rsplit_once(':') {
        Some((n, p)) => (n, p.parse::<u16>().ok()?),
        None => (host, 80),
    };
    matches!(name, "127.0.0.1" | "localhost").then(|| format!("127.0.0.1:{port}"))
}

fn ace_up(addr: &str) -> bool {
    painter_run::local(addr, "GET", "/v1/models", None, Duration::from_secs(2)).is_some_and(|(s, _)| (200..300).contains(&s))
}

/// audio.js aceSetupLine: uv putting the music engine's packages back, in plain words, or "".
pub fn ace_setup_line(l: &str) -> String {
    let t = js::trim(l);
    if regex::Regex::new(r"(?i)^Creating virtual environment").unwrap().is_match(t) {
        return "setting up the music engine".into();
    }
    match regex::Regex::new(r"^(Downloading|Downloaded|Prepared|Installed|Resolved|Building|Built|Uninstalled)\b(.*)$").unwrap().captures(t) {
        Some(c) => format!("setting up the music engine: {}", js::slice(&regex::Regex::new(r"\s+").unwrap().replace_all(&format!("{}{}", &c[1], &c[2]), " "), 60)),
        None => String::new(),
    }
}

/// Ends the music engine and the Python it started (audio.js killTree): Windows ends the whole tree; elsewhere uv is
/// stopped and then any ACE-Step server left of it.
fn stop_ace(mk: &Mk, kid: &mut Box<dyn crate::runner::Kid>) {
    let win = matches!(mk.env.os, super::Os::Win);
    if win {
        let _ = mk.way.outside.run("taskkill", &["/PID".into(), kid.pid().to_string(), "/T".into(), "/F".into()], Duration::from_secs(8));
    }
    kid.stop();
    if !win {
        let _ = mk.way.outside.run("pkill", &["-f".into(), "acestep-api".into()], Duration::from_secs(8));
    }
}

/// audio.js startAce: ACE-Step's own server, started for this song (offline, so it can't fetch models by itself).
fn start_ace(mk: &Mk, addr: &str) -> Result<Box<dyn crate::runner::Kid>, String> {
    let cfg = &mk.env.cfg;
    let win = matches!(mk.env.os, super::Os::Win);
    if ace_up(addr) {
        // A music engine this job didn't start is never reused: on Windows it is ended first (stopStrayAce).
        if win {
            let ps = "Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'acestep-api' } | ForEach-Object { taskkill /PID $_.ProcessId /T /F | Out-Null }";
            let _ = mk.way.outside.run("powershell.exe", &["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), ps.into()], Duration::from_secs(15));
            for _ in 0..20 {
                if !ace_up(addr) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        if ace_up(addr) {
            return Err(format!("Another music engine is still running on port {ACE_PORT} and wouldn't stop. Restart this replicant matrix, then ask for the song again."));
        }
    }
    let Some(m) = mk.env.machine.as_ref() else { return Err("The music engine can't start without the computer's details.".into()) };
    let mut env = mk.way.env.clone();
    for (k, v) in crate::workshop::uv_env_of(cfg, m.os()) {
        env.insert(k, v);
    }
    for (k, v) in [("ACESTEP_API_HOST", "127.0.0.1".to_string()), ("ACESTEP_API_PORT", ACE_PORT.to_string()), ("HF_HOME", js::ps(&models_dir(cfg).join("audio"))), ("HF_HUB_OFFLINE", "1".into()), ("TRANSFORMERS_OFFLINE", "1".into()), ("ACESTEP_DOWNLOAD_SOURCE", "huggingface".into())] {
        env.insert(k.into(), v);
    }
    // uv runs it from ACE-Step's own folder (Node's cwd; here uv's --directory, as the launcher sets no folder).
    let uv = js::ps(&workshop_dir(cfg).join(m.exe_name("uv")));
    let args = vec!["--directory".to_string(), js::ps(&ace_dir(cfg)), "run".into(), "acestep-api".into()];
    let mut kid = mk.way.outside.keep(&uv, &args, &env)?;
    (mk.state)("painting", "Composing (starting the music engine)");
    let t0 = Instant::now();
    let (mut setup, mut last_line, mut said) = (String::new(), Instant::now(), false);
    loop {
        let long = t0.elapsed() < Duration::from_secs(600) || (!setup.is_empty() && last_line.elapsed() < Duration::from_secs(300) && t0.elapsed() < Duration::from_secs(40 * 60));
        if !long {
            break;
        }
        if mk.stop.load(Ordering::SeqCst) {
            stop_ace(mk, &mut kid);
            return Err("Stopped.".into());
        }
        while let Some(l) = kid.line(Duration::from_millis(1)) {
            let st = ace_setup_line(&l);
            if !st.is_empty() {
                setup = st.clone();
                last_line = Instant::now();
                (mk.state)("painting", &format!("Composing ({st})"));
                if st.starts_with("setting up") && !said {
                    said = true;
                    (mk.log)("music", "the music engine is putting its Python packages back first; that can take a while");
                    (mk.emit)(json!({ "type": "announce", "text": "The music engine is setting itself up again first (putting its Python packages back). That can take a while; the song starts after." }));
                }
            }
        }
        if kid.ended().is_some() {
            let log = crate::runner::tail(&kid.log(), 300);
            return Err(format!("The music engine stopped while starting: {log}"));
        }
        if ace_up(addr) {
            return Ok(kid);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    stop_ace(mk, &mut kid);
    Err(if setup.is_empty() { "The music engine took too long to start.".into() } else { format!("The music engine was still setting itself up ({setup}) and took too long. Ask for the song again to let it finish, or press Repair on the audio tools in Settings, Engines.") })
}

/// audio.js newestSong: ACE-Step's own output folder, the newest .wav made since `since`.
fn newest_song(cfg: &Value, since: std::time::SystemTime) -> Option<PathBuf> {
    let dir = ace_dir(cfg).join(".cache").join("acestep").join("tmp").join("api_audio");
    let mut all: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_lowercase().ends_with(".wav"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(t, _)| *t >= since)
        .collect();
    all.sort_by_key(|x| std::cmp::Reverse(x.0));
    all.into_iter().next().map(|x| x.1)
}

/// audio.js makeMusic: the song asked of ACE-Step's server, waited for, and its file kept at `out`.
fn make_music(mk: &Mk, job: &Value, out: &Path, ace_url: Option<&str>, progress: &dyn Fn(f64, f64)) -> Result<String, String> {
    let cfg = &mk.env.cfg;
    let base = ace_url.map(str::to_string).unwrap_or_else(|| format!("http://127.0.0.1:{ACE_PORT}"));
    let Some(addr) = local_addr(&base) else { return Err("The music engine pointed somewhere other than this replicant matrix.".into()) };
    let mut kid = if ace_url.is_none() { Some(start_ace(mk, &addr)?) } else { None };
    (mk.state)("painting", "Composing (composing)");
    let r = (|| {
        let post = |p: &str, body: &Value| painter_run::local(&addr, "POST", p, Some(&serde_json::to_vec(body).unwrap_or_default()), Duration::from_secs(15));
        let lyrics = if truthy(job.get("lyrics")) { job["lyrics"].clone() } else { json!("[Instrumental]") };
        let body = json!({ "prompt": job["prompt"], "lyrics": lyrics, "audio_duration": js::num(js::number(job.get("seconds")).max(10.0)), "batch_size": 1, "audio_format": "wav", "vocal_language": "en", "thinking": false });
        let Some((st, raw)) = post("/release_task", &body) else { return Err("The music engine didn't answer.".to_string()) };
        if !(200..300).contains(&st) {
            return Err(format!("The music engine refused the job ({st}): {}", js::slice(&String::from_utf8_lossy(&raw), 200)));
        }
        let rel: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let task = rel.pointer("/data/task_id").filter(|v| !v.is_null()).or_else(|| rel.get("task_id")).filter(|v| !v.is_null()).cloned();
        let Some(task) = task else {
            (mk.log)("music", &format!("release_task answered without a task id: {}", js::slice(&rel.to_string(), 300)));
            return Err("The music engine didn't start the song properly, so I couldn't collect it. Ask me again; if it keeps happening, restart Lightsmith. (Details are in the logbook.)".into());
        };
        let t0 = std::time::SystemTime::now() - Duration::from_secs(5);
        let started = Instant::now();
        let from_folder = |out: &Path| -> Option<String> {
            let f = newest_song(cfg, t0)?;
            std::fs::copy(f, out).ok()?;
            Some(js::ps(out))
        };
        while started.elapsed() < Duration::from_secs(20 * 60) {
            std::thread::sleep(Duration::from_millis(1500));
            if mk.stop.load(Ordering::SeqCst) {
                return Err("Stopped.".into());
            }
            let Some((_, raw)) = post("/query_result", &json!({ "task_id_list": [task] })) else { continue };
            let q: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            let list = q.get("data").and_then(Value::as_array).or(q.as_array()).cloned().unwrap_or_default();
            let Some(item) = list.into_iter().find(|x| x.get("task_id") == Some(&task)) else { continue };
            if item["status"] == 0 {
                continue;
            }
            if item["status"] == 2 {
                let why = if truthy(item.get("result")) { js::string(item.get("result")) } else { js::string_or_empty(item.get("error")) };
                return Err(format!("The music engine couldn't make it: {}", js::slice(&why, 200)));
            }
            let mut res = item.get("result").cloned().unwrap_or(Value::Null);
            if let Some(s) = res.as_str() {
                res = serde_json::from_str(s).unwrap_or(Value::Null);
            }
            let first = if res.is_array() { res.get(0).cloned().unwrap_or(Value::Null) } else { res };
            let Some(file) = first.get("file").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))) else {
                if let Some(f) = from_folder(out) {
                    progress(100.0, 100.0);
                    return Ok(f);
                }
                (mk.log)("music", &format!("query_result finished with no file: {}", js::slice(&item.to_string(), 300)));
                return Err("The music engine said the song was finished but didn't hand over a file. Ask me again; if it keeps happening, restart Lightsmith.".into());
            };
            // The file's address: a path on the engine, or a whole address that must be this computer.
            let (faddr, fpath) = if file.starts_with("http://") || file.starts_with("https://") {
                let Some(a) = local_addr(&file) else { return Err("The music engine pointed somewhere other than this replicant matrix.".into()) };
                let p = file.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap_or_else(|| "/".into());
                (a, p)
            } else if file.starts_with('/') {
                (addr.clone(), file.clone())
            } else {
                (addr.clone(), format!("/{file}"))
            };
            let Some((_, bytes)) = painter_run::local(&faddr, "GET", &fpath, None, Duration::from_secs(15)) else { return Err("The music engine didn't hand over the song.".into()) };
            std::fs::write(out, bytes).map_err(|e| e.to_string())?;
            progress(100.0, 100.0);
            return Ok(js::ps(out));
        }
        // A song that finished but was never reported: from ACE-Step's own folder, if it's newer than this job.
        if let Some(f) = from_folder(out) {
            progress(100.0, 100.0);
            return Ok(f);
        }
        Err("The music took too long.".into())
    })();
    if let Some(k) = kid.as_mut() {
        stop_ace(mk, k);
    }
    r
}

// ---------------------------------------------------------------- the quick hand-back (brain-words.js)

const NUM_WORDS: &[(&str, usize)] = &[("a", 1), ("an", 1), ("one", 1), ("two", 2), ("both", 2), ("pair", 2), ("couple", 2), ("three", 3), ("four", 4), ("five", 5), ("six", 6), ("seven", 7), ("eight", 8), ("nine", 9), ("ten", 10), ("few", 3), ("several", 3), ("some", 2)];

/// brain-words.js askedCount: how many pictures or clips the words ask for.
pub fn asked_count(text: &str) -> usize {
    let t = regex::Regex::new(r"\ba (few|couple|pair)\b").unwrap().replace_all(&text.to_lowercase(), "$1").to_string();
    let re = regex::Regex::new(r"\b(\d{1,2}|a|an|one|two|both|pair|couple|three|four|five|six|seven|eight|nine|ten|few|several|some)\b(?:\s+(?:of\s+)?(?:\w+\s+){0,3}?)(pictures?|images?|photos?|drawings?|paintings?|versions?|variations?|options?|clips?|videos?|wallpapers?|icons?|logos?)\b").unwrap();
    if let Some(m) = re.captures(&t) {
        let n = if m[1].chars().all(|c| c.is_ascii_digit()) { m[1].parse().unwrap_or(0) } else { NUM_WORDS.iter().find(|(w, _)| *w == &m[1]).map_or(0, |x| x.1) };
        if n > 0 {
            return if m[2].ends_with('s') { n.max(2) } else { n };
        }
    }
    if regex::Regex::new(r"\b(pictures|images|photos|drawings|paintings|versions|variations|clips|videos|wallpapers|icons|logos)\b").unwrap().is_match(&t) {
        2
    } else {
        1
    }
}

/// brain-words.js quickHandBack: a picture or clip that was all the user asked for is shown with a short line instead
/// of loading the brain back onto the card. `calls` are the reply's tool calls; `expect` what the turn asked for.
pub fn quick_hand_back(cfg: &Value, painted: &Painted, calls: &[Value], expect: Option<&super::guards::Expect>, turn_text: &str) -> Option<&'static str> {
    if cfg.get("pictureNoWait") == Some(&Value::Bool(false)) {
        return None;
    }
    if calls.is_empty() || !calls.iter().all(|c| matches!(c.pointer("/function/name").and_then(Value::as_str), Some("make_image" | "make_video"))) {
        return None;
    }
    // A call failed, or the brain never left: talk as usual.
    if !painted.brain_left || painted.count != calls.len() {
        return None;
    }
    let ex = expect?;
    if !["picture", "show", "video"].contains(&ex.kind.as_str()) || !ex.also.is_empty() {
        return None;
    }
    let total = painted.count;
    if total < asked_count(turn_text) {
        return None;
    }
    let video = painted.kind == "video";
    Some(match (total > 1, video) {
        (true, true) => "Here are the clips. Tell me what to change, or ask for more.",
        (true, false) => "Here are the pictures. Tell me what to change, or ask for more.",
        (false, true) => "Here's the clip. Tell me what to change, or ask for another.",
        (false, false) => "Here's the picture. Tell me what to change, or ask for another.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn song_titles_and_file_names_read_as_nodes() {
        assert_eq!(song_title("", "chiptune, upbeat, 140 bpm, retro", "music"), "Chiptune, upbeat, 140 bpm");
        assert_eq!(song_title("  Rainy  \"Day\" ", "x", "music"), "Rainy Day");
        assert_eq!(song_title("", "", "sfx"), "Sound effect");
        assert_eq!(song_title("", "heavy wooden door creaking open in a stone hall", "sfx"), "Heavy wooden door creaking open in a");
        assert_eq!(song_file_name("Rainy Day Lo-fi", "2026-12-20", "1a2b3c4d99"), "2026-12-20-rainy-day-lo-fi-1a2b3c4d.wav");
        assert_eq!(song_file_name("Café ½", "2026-12-20", "1a2b3c4d"), "2026-12-20-cafe-1a2b3c4d.wav");
        assert_eq!(song_file_name("", "2026-12-20", "1a2b3c4d"), "2026-12-20-1a2b3c4d.wav");
    }

    #[test]
    fn edit_prompts_and_sizes() {
        assert_eq!(edit_prompt("Swap his hat for a tiara"), "Swap his hat for a tiara. Keep everything else exactly as it is: faces and who people are, expressions, pose, lighting, background and framing.");
        assert_eq!(edit_prompt("Make the sky red, keep the rest"), "Make the sky red, keep the rest");
        assert_eq!(size_like(1024, 1024), Some((1024.0, 1024.0)));
        assert_eq!(size_like(4000, 3000), Some((1184.0, 880.0)));
        assert_eq!(size_like(0, 10), None);
    }

    #[test]
    fn counts_and_types_asked_for() {
        assert_eq!(asked_count("draw a cat"), 1);
        assert_eq!(asked_count("make 3 pictures of a dog"), 3);
        assert_eq!(asked_count("make a couple of pictures"), 2);
        assert_eq!(asked_count("show me pictures of boats"), 2);
        assert_eq!(named_type("make a song and save it as an mp3"), "mp3");
        assert_eq!(named_type("a JPG file please"), "jpg");
        assert_eq!(named_type("draw a cat"), "");
    }

    #[test]
    fn save_to_points_where_node_does() {
        let cfg = json!({ "innDir": "/inn" });
        // A whole path as path.resolve writes it on this system (Windows puts the drive in front).
        let at = |p: &str| Some(js::resolve(Path::new(p)));
        assert_eq!(where_to(&cfg, "~/Pictures/logo.png", "a.png", "/home/u"), at("/home/u/Pictures/logo.png"));
        assert_eq!(where_to(&cfg, "logo.png", "a.png", "/home/u"), at("/inn/documents/logo.png"));
        assert_eq!(where_to(&cfg, "Pictures/", "a.png", "/home/u"), at("/home/u/Pictures/a.png"));
        assert_eq!(where_to(&cfg, "/tmp/out", "a.png", "/home/u"), at("/tmp/out/a.png"));
        assert_eq!(where_to(&cfg, " ", "a.png", "/home/u"), None);
    }

    #[test]
    fn music_setup_lines() {
        assert_eq!(ace_setup_line("Creating virtual environment at: .venv"), "setting up the music engine");
        assert_eq!(ace_setup_line("Downloading torch   (2.4GiB)"), "setting up the music engine: Downloading torch (2.4GiB)");
        assert_eq!(ace_setup_line("hello"), "");
    }
}
