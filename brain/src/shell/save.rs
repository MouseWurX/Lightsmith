// Keeping what Lightsmith made as another file type: POST /api/save-as (pictures, clips, songs; save-as.js saveAs) and
// POST /api/diagram/save (a diagram the chat window drew, as PNG, SVG or PDF; diagram.js saveExport). The original is
// always kept. Conversions go through the Office Hand's helpers (FFmpeg, and the system's own picture converter on
// Windows and Mac: agent/office_hand.rs).

use crate::files::{encode_uri_component, find_output, output_dirs};
use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// SAVE_AS: the file types offered for each kind of thing made, in the order the row shows them.
pub const SAVE_AS: &[(&str, &[&str])] = &[("image", &["png", "jpg", "webp", "gif"]), ("video", &["mp4", "webm", "gif"]), ("audio", &["wav", "mp3", "ogg", "flac"]), ("diagram", &["png", "svg", "pdf"])];
/// Pictures Windows and Mac convert without FFmpeg.
const BUILT_IN: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp"];

fn ext_of(f: &str) -> String {
    crate::agent::doc_text::ext_of(f)
}

/// save-as.js kindOfMade.
pub fn kind_of_made(name: &str) -> Option<&'static str> {
    Some(match ext_of(name).as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => "image",
        "mp4" | "webm" | "mov" => "video",
        "wav" | "mp3" | "ogg" | "flac" | "m4a" => "audio",
        "mmd" => "diagram",
        _ => return None,
    })
}

fn types_for(kind: &str) -> &'static [&'static str] {
    SAVE_AS.iter().find(|(k, _)| *k == kind).map(|(_, l)| *l).unwrap_or(&[])
}

/// save-as.js needsFfmpeg on this system ("win32", "darwin", "linux").
pub fn needs_ffmpeg(platform: &str, from: &str, to: &str) -> bool {
    let builtin = (platform == "win32" || platform == "darwin") && BUILT_IN.contains(&from) && BUILT_IN.contains(&to);
    !(kind_of_made(&format!("x.{from}")) == Some("image") && kind_of_made(&format!("x.{to}")) == Some("image") && builtin)
}

/// save-as.js madeFile: a name made here, in one of the output folders; its full path.
fn made_file(b: &Brain, cfg: &Value, name: &str) -> Option<PathBuf> {
    let base = super::base(Path::new(name));
    if base.is_empty() || base.starts_with('.') {
        return None;
    }
    let f = find_output(cfg, &b.machine, &base);
    if !f.exists() {
        return None;
    }
    let low = |p: &Path| js::ps(&js::resolve(p)).to_lowercase();
    let dir = low(f.parent()?);
    output_dirs(cfg, &b.machine).iter().any(|d| low(Path::new(d)) == dir).then_some(f)
}

fn done(file: &Path, kind: Option<&str>) -> Value {
    let name = super::base(file);
    json!({ "file": js::ps(file), "name": name, "url": format!("/images/{}", encode_uri_component(&name)), "kind": kind })
}

/// What saveAs gives back: the file, or that FFmpeg is missing.
pub enum Saved {
    File(Value),
    NeedFfmpeg,
}

/// save-as.js saveAs. Err is the plain words the row shows.
pub fn save_as(b: &Brain, cfg: &Value, name: &str, format: &str) -> Result<Saved, String> {
    let Some(src) = made_file(b, cfg, name) else { return Err("That isn't something Lightsmith made (or it was moved).".into()) };
    let srcs = js::ps(&src);
    let kind = kind_of_made(&srcs);
    let to = format.to_lowercase();
    let to = if to == "jpeg" { "jpg".to_string() } else { to };
    let Some(kind) = kind.filter(|k| *k != "diagram") else { return Err("Diagrams are saved by the window that drew them.".into()) };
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
        return Ok(Saved::File(done(&src, Some(kind))));
    }
    let out = src.with_extension(&to);
    let out_kind = if kind_of_made(&js::ps(&out)) == Some("video") && to == "gif" { Some("image") } else { kind_of_made(&js::ps(&out)) };
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    if size(&out) > 0 {
        return Ok(Saved::File(done(&out, out_kind)));
    }
    let desk = b.desk();
    let env = desk.env_now().map_err(|u| format!("not ported yet: {}", u.0))?;
    let stop = AtomicBool::new(false);
    let ox = crate::agent::office_hand::Ox::new(&env, desk.now(), desk.office_run(), &stop).map_err(|u| format!("not ported yet: {}", u.0))?;
    if needs_ffmpeg(&b.machine.platform, &from, &to) && ox.ffmpeg().is_none() {
        return Ok(Saved::NeedFfmpeg);
    }
    let outs = js::ps(&out);
    if kind == "image" {
        crate::agent::office_hand::picture_job(&ox, &srcs, &outs, &json!({}))?;
    } else {
        crate::agent::office_hand::media_job(&ox, &srcs, &outs, &json!({}), false)?;
    }
    if size(&out) == 0 {
        return Err("The converter finished but left no file.".into());
    }
    Ok(Saved::File(done(&out, out_kind)))
}

/// The Set it up card for FFmpeg (brain-setup-offers.js offerSetup with quiet), or null when this computer can't have
/// it. Nothing downloads until the card is pressed.
fn ffmpeg_offer(b: &Brain, cfg: &Value) -> Value {
    let Some(n) = crate::agent::setup_offer::need("ffmpeg") else { return Value::Null };
    let plan = crate::agent::setup_offer::plan_for(n, &crate::models::list(cfg, &b.machine), &crate::models::hardware(cfg, &b.machine));
    if plan["kind"] == "none" {
        return Value::Null;
    }
    let desk = b.desk();
    let id: String = crate::agent::live::random_bytes(6).iter().map(|x| format!("{x:02x}")).collect();
    desk.add_offer(crate::agent::live::Offer { id: id.clone(), sw: None, plan: Some(plan.clone()), job: None, at: desk.now(), folder: None });
    crate::logbook::log(cfg, "setup", &format!("offered ffmpeg: {}", js::string(plan.get("kind"))));
    let or = |k: &str, d: Value| plan.get(k).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(d);
    json!({
        "type": "offer-setup", "id": id, "need": "ffmpeg", "kind": plan["kind"], "say": n.say, "what": n.what,
        "items": or("items", json!([])), "size": or("size", json!("")), "sizeGB": or("sizeGB", json!(0)),
        "freeGB": plan.get("freeGB").cloned().unwrap_or(Value::Null), "short": or("short", json!(0)), "note": or("note", json!("")),
        "model": or("model", Value::Null), "carryOn": false
    })
}

/// Puts a saved file on the Made list (made.json), as Node's brain.made.add does; a failure changes nothing.
fn made_add(b: &Brain, file: &str, tool: &str) {
    let desk = b.desk();
    if let Ok(env) = desk.env_now() {
        let _ = crate::agent::file_tools::made_add(&env, file, tool, "", desk.now());
    }
}

fn body_str(c: &Call, k: &str) -> String {
    js::string_or_empty(c.body.as_ref().and_then(|v| v.get(k)))
}

/// POST /api/save-as { name, format }.
pub fn post_save_as(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    match save_as(b, &cfg, &body_str(c, "name"), &body_str(c, "format")) {
        Ok(Saved::NeedFfmpeg) => Reply::ok(json!({ "ok": false, "need": "ffmpeg", "offer": ffmpeg_offer(b, &cfg) })),
        Ok(Saved::File(r)) => {
            made_add(b, r["file"].as_str().unwrap_or(""), "save_as");
            let mut out = json!({ "ok": true });
            for (k, v) in r.as_object().into_iter().flatten() {
                out[k] = v.clone();
            }
            Reply::ok(out)
        }
        Err(e) => Reply::ok(json!({ "ok": false, "why": e })),
    }
}

/// diagram.js FORMATS.
const DIAGRAM_FORMATS: &[&str] = &["png", "svg", "pdf"];
const DIAGRAM_MAX: usize = 25 * 1024 * 1024;

/// diagram.js saveExport: the finished file the chat window made, saved next to the diagram's text. Checked: the
/// diagram is one made here, the file really is that type, and an SVG carries no scripts.
pub fn save_export(b: &Brain, cfg: &Value, name: &str, format: &str, data: &str) -> Result<Value, String> {
    let base = super::base(Path::new(name));
    let ok_name = base.len() > 4 && base.ends_with(".mmd") && base.chars().all(|ch| ch.is_ascii_alphanumeric() || "_.-".contains(ch));
    if !ok_name {
        return Err("Unknown diagram.".into());
    }
    let src = find_output(cfg, &b.machine, &base);
    if !src.exists() {
        return Err("That diagram isn't in Lightsmith's folder any more.".into());
    }
    let ext = format.to_lowercase();
    if !DIAGRAM_FORMATS.contains(&ext.as_str()) {
        return Err(format!("Diagrams are saved as {}.", DIAGRAM_FORMATS.join(", ")));
    }
    let buf = crate::crypto::base64_decode(data);
    if buf.is_empty() || buf.len() > DIAGRAM_MAX {
        return Err("That file is empty or too big.".into());
    }
    if ext == "png" && !buf.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        return Err("That isn't a PNG.".into());
    }
    if ext == "pdf" && !buf.starts_with(b"%PDF-") {
        return Err("That isn't a PDF.".into());
    }
    if ext == "svg" {
        let t = String::from_utf8_lossy(&buf);
        let svg = regex::Regex::new(r"(?i)<svg[\s>]").unwrap();
        let script = fancy_regex::Regex::new(r"(?is)<script|\bon\w+\s*=|javascript:|<foreignObject[^>]*>.*?<iframe").unwrap();
        if !svg.is_match(&t) {
            return Err("That isn't an SVG.".into());
        }
        if script.is_match(&t).unwrap_or(true) {
            return Err("That SVG has scripts in it, so it isn't saved.".into());
        }
    }
    let file = src.with_file_name(format!("{}.{ext}", base.trim_end_matches(".mmd")));
    std::fs::write(&file, &buf).map_err(|e| e.to_string())?;
    let mut out = done(&file, None);
    if let Some(o) = out.as_object_mut() {
        o.remove("kind");
    }
    // The copy make_diagram's save_to asked for, now that the diagram is drawn (never over another file).
    if let Some(want) = crate::agent::diagram::take_wait(&base, &ext) {
        let desk = b.desk();
        let kept = desk.env_now().and_then(|env| crate::agent::making::keep_at_with(&env, desk.now(), &AtomicBool::new(false), &js::ps(&file), &want));
        match kept.unwrap_or_else(|u| Err(u.0)) {
            Ok(Some(copy)) => out["copy"] = json!(copy),
            Ok(None) => {}
            Err(e) => out["copyError"] = json!(e),
        }
    }
    Ok(out)
}

/// POST /api/diagram/save { name, format, data (base64) }.
pub fn post_diagram_save(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    match save_export(b, &cfg, &body_str(c, "name"), &body_str(c, "format"), &body_str(c, "data")) {
        Ok(r) => {
            made_add(b, r["file"].as_str().unwrap_or(""), "make_diagram");
            let mut out = json!({ "ok": true });
            for (k, v) in r.as_object().into_iter().flatten() {
                out[k] = v.clone();
            }
            Reply::ok(out)
        }
        Err(e) => Reply::ok(json!({ "ok": false, "why": e })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_is_needed_except_for_built_in_pictures_on_windows_and_mac() {
        assert!(!needs_ffmpeg("win32", "png", "jpg"));
        assert!(!needs_ffmpeg("darwin", "jpeg", "gif"));
        assert!(needs_ffmpeg("linux", "png", "jpg"));
        assert!(needs_ffmpeg("win32", "png", "webp"));
        assert!(needs_ffmpeg("win32", "wav", "mp3"));
    }

    #[test]
    fn kinds_follow_the_ending() {
        assert_eq!(kind_of_made("a.JPEG"), Some("image"));
        assert_eq!(kind_of_made("a.m4a"), Some("audio"));
        assert_eq!(kind_of_made("a.mmd"), Some("diagram"));
        assert_eq!(kind_of_made("a.exe"), None);
    }
}
