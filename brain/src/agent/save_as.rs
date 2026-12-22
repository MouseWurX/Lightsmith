// Save as (save-as.js): a copy of a picture, clip, song or sound the app made, in another file type. The original is
// always kept. Pictures are converted with what the system has (PowerShell on Windows and sips on a Mac for PNG, JPG,
// GIF and BMP), everything else with FFmpeg (office_hand.rs picture_job and media_job, the Office Hand's own
// converters). Used three ways:
//   - the save_as tool ("save that song as an mp3" after the fact; "last" is the newest thing made of a kind that fits);
//   - a type named in the ask ("a picture of a fox as a jpg"): what was just made is kept in that type as well, and the
//     tool's answer starts "Also saved as ..." (brain-tool-runs.js autoSaveAs and savesInto, making.rs);
//   - save_to with another ending (".jpg" for a painted PNG) converts first, then copies (save-to.js keepAt).
// With FFmpeg missing where it is needed, the Set it up card for FFmpeg is offered instead.

use super::office_hand::{self, Ox};
use super::Env;
use crate::js;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The file types offered for each kind of thing the app makes, in the order the chat's Save as row shows them.
pub const SAVE_AS: &[(&str, &[&str])] = &[("image", &["png", "jpg", "webp", "gif"]), ("video", &["mp4", "webm", "gif"]), ("audio", &["wav", "mp3", "ogg", "flac"]), ("diagram", &["png", "svg", "pdf"])];
const EXT_KIND: &[(&str, &str)] = &[("png", "image"), ("jpg", "image"), ("jpeg", "image"), ("webp", "image"), ("gif", "image"), ("bmp", "image"), ("mp4", "video"), ("webm", "video"), ("mov", "video"), ("wav", "audio"), ("mp3", "audio"), ("ogg", "audio"), ("flac", "audio"), ("m4a", "audio"), ("mmd", "diagram")];
/// Pictures Windows and Mac convert without FFmpeg.
const BUILT_IN: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp"];

fn ext_of(f: &str) -> String {
    Path::new(f).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// save-as.js kindOfMade.
pub fn kind_of_made(name: &str) -> Option<&'static str> {
    let e = ext_of(name);
    EXT_KIND.iter().find(|(x, _)| *x == e).map(|(_, k)| *k)
}

/// The types offered for a kind.
pub fn types_for(kind: &str) -> &'static [&'static str] {
    SAVE_AS.iter().find(|(k, _)| *k == kind).map_or(&[], |(_, l)| *l)
}

/// save-as.js needsFfmpeg on this system ("win", "mac" or "linux").
pub fn needs_ffmpeg(from: &str, to: &str, os: &str) -> bool {
    let pic = |e: &str| EXT_KIND.iter().any(|(x, k)| *x == e && *k == "image");
    if pic(from) && pic(to) {
        return !((os == "win" || os == "mac") && BUILT_IN.contains(&from) && BUILT_IN.contains(&to));
    }
    true
}

/// config.js outputDirs: where the app keeps what it makes, each once.
fn output_dirs(cfg: &Value) -> Vec<PathBuf> {
    let mut all: Vec<Value> = ["painterDir", "defaultPainterDir", "saveDir"].iter().map(|k| cfg.get(*k).cloned().unwrap_or(Value::Null)).collect();
    all.extend(cfg.get("saveDirsUsed").and_then(Value::as_array).cloned().unwrap_or_default());
    let mut out: Vec<PathBuf> = Vec::new();
    for d in all.iter().filter_map(Value::as_str).map(str::trim).filter(|d| !d.is_empty()) {
        let p = js::resolve(Path::new(d));
        if !out.iter().any(|o| js::ps(o).to_lowercase() == js::ps(&p).to_lowercase()) {
            out.push(p);
        }
    }
    out
}

/// save-as.js madeFile: a name the app made, in one of its own folders, as a full path.
fn made_file(cfg: &Value, name: &str) -> Option<PathBuf> {
    let base = Path::new(name).file_name()?.to_string_lossy().to_string();
    if base.is_empty() || base.starts_with('.') {
        return None;
    }
    let dirs = output_dirs(cfg);
    let f = dirs.iter().map(|d| d.join(&base)).find(|f| f.exists()).unwrap_or_else(|| Path::new(&js::string_or_empty(cfg.get("painterDir"))).join(&base));
    if !f.exists() {
        return None;
    }
    let dir = js::ps(&js::resolve(f.parent()?)).to_lowercase();
    dirs.iter().any(|d| js::ps(d).to_lowercase() == dir).then_some(f)
}

/// A copy kept in another type: its full path, name, link for the chat and kind; or FFmpeg is needed and missing.
#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    Done { file: String, name: String, url: String, kind: String },
    NeedFfmpeg,
}

fn done(file: &Path, kind: &str) -> Kept {
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Kept::Done { file: js::ps(file), url: format!("/images/{}", crate::files::encode_uri_component(&name)), name, kind: kind.to_string() }
}

/// save-as.js saveAs: one of the app's files kept as another type (the file already there when it is). Err is a plain
/// message.
pub fn save_as(ox: &Ox, name: &str, format: &str) -> Result<Kept, String> {
    let cfg = &ox.env.cfg;
    let Some(src) = made_file(cfg, name) else { return Err("That isn't something the app made (or it was moved).".into()) };
    let srcs = js::ps(&src);
    let kind = kind_of_made(&srcs);
    let to = format.to_lowercase();
    let to = if to == "jpeg" { "jpg".to_string() } else { to };
    let kind = match kind {
        None | Some("diagram") => return Err("Diagrams are saved by the window that drew them.".into()),
        Some(k) => k,
    };
    if !types_for(kind).contains(&to.as_str()) {
        let what = match kind {
            "image" => "Pictures",
            "video" => "Clips",
            _ => "Songs and sounds",
        };
        return Err(format!("{what} can be saved as {}.", types_for(kind).join(", ").to_uppercase()));
    }
    let from = ext_of(&srcs);
    if from == to || (from == "jpeg" && to == "jpg") {
        return Ok(done(&src, kind));
    }
    let out = src.with_extension(&to);
    let out_kind = if kind_of_made(&js::ps(&out)) == Some("video") && to == "gif" { "image" } else { kind_of_made(&js::ps(&out)).unwrap_or(kind) };
    if std::fs::metadata(&out).is_ok_and(|m| m.len() > 0) {
        return Ok(done(&out, out_kind));
    }
    if needs_ffmpeg(&from, &to, ox.os_key()) && ox.ffmpeg_exe().is_none() {
        return Ok(Kept::NeedFfmpeg);
    }
    let outs = js::ps(&out);
    if kind == "image" {
        office_hand::picture_job(ox, &srcs, &outs, &json!({}))?;
    } else {
        office_hand::media_job(ox, &srcs, &outs, &json!({}), false)?;
    }
    if !std::fs::metadata(&out).is_ok_and(|m| m.len() > 0) {
        return Err("The converter finished but left no file.".into());
    }
    Ok(done(&out, out_kind))
}

/// The save_as tool's "last": the newest thing made of a kind that can be kept as `to`, by its name.
pub fn last_made(env: &Env, to: &str) -> Option<String> {
    let kinds: Vec<&str> = SAVE_AS.iter().filter(|(k, l)| *k != "diagram" && l.contains(&to)).map(|(k, _)| *k).collect();
    let p = super::file_tools::made_last(env, &kinds)?;
    Some(Path::new(&p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(p))
}

/// save-as.js saveAsTool summary.
pub fn summary(args: &Value) -> String {
    let name = if js::truthy(args.get("name")) { js::string(args.get("name")) } else { "last".into() };
    format!("save as {}: {}", js::string_or_empty(args.get("format")).to_uppercase(), js::slice(&name, 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_only_where_the_system_cant() {
        assert!(!needs_ffmpeg("png", "jpg", "win"));
        assert!(!needs_ffmpeg("png", "gif", "mac"));
        assert!(needs_ffmpeg("png", "jpg", "linux"));
        assert!(needs_ffmpeg("png", "webp", "win"));
        assert!(needs_ffmpeg("wav", "mp3", "win"));
    }

    #[test]
    fn kinds_and_types() {
        assert_eq!(kind_of_made("a/b/song.MP3"), Some("audio"));
        assert_eq!(kind_of_made("x.mmd"), Some("diagram"));
        assert_eq!(kind_of_made("x.txt"), None);
        assert_eq!(types_for("video"), &["mp4", "webm", "gif"]);
        assert_eq!(summary(&json!({ "format": "mp3" })), "save as MP3: last");
    }

    #[test]
    fn only_the_apps_own_files() {
        let dir = std::env::temp_dir().join(format!("ls-saveas-{}", std::process::id()));
        let out = dir.join("made");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("fox.png"), b"png").unwrap();
        std::fs::write(dir.join("other.png"), b"png").unwrap();
        let cfg = json!({ "painterDir": js::ps(&out) });
        assert_eq!(made_file(&cfg, "fox.png"), Some(out.join("fox.png")));
        assert_eq!(made_file(&cfg, &js::ps(&dir.join("made").join("fox.png"))), Some(out.join("fox.png")));
        assert_eq!(made_file(&cfg, "other.png"), None);
        assert_eq!(made_file(&cfg, ".hidden"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
