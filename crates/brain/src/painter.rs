// Bob's own painter: stable-diffusion.cpp for pictures (Z-Image, Flux), picture edits and video (Wan). The usual
// route is sd-server, which keeps the picture model loaded between pictures (painter-server.js); sd-cli is the
// one-shot fallback (painter.js paint). What each is started with, and the request sd-server's own API gets, is built
// here and checked byte for byte against Bob's in tests/painter_args.rs. Starting, watching and stopping them (the
// idle unload, the graphics-card headroom, the restarts) is not ported yet: the agent's picture tools and POST
// /api/more-pictures stay Node's (PORT.md, "Pictures").

use crate::js::{self, get, truthy};
use serde_json::{json, Map, Value};
use std::path::Path;

/// Which file each flag carries, in sd-cli's order.
const FLAG: [(&str, &str); 11] = [
    ("diffusionModel", "--diffusion-model"),
    ("highNoiseDiffusionModel", "--high-noise-diffusion-model"),
    ("model", "-m"),
    ("vae", "--vae"),
    ("audioVae", "--audio-vae"),
    ("llm", "--llm"),
    ("embeddingsConnectors", "--embeddings-connectors"),
    ("llmVision", "--llm_vision"),
    ("t5xxl", "--t5xxl"),
    ("clipL", "--clip_l"),
    ("clipVision", "--clip_vision"),
];
/// The files modelGB adds up (tuning.js FILE_KEYS).
const FILE_KEYS: [&str; 11] = ["diffusionModel", "highNoiseDiffusionModel", "model", "vae", "llm", "t5xxl", "clipL", "clipVision", "llmVision", "embeddingsConnectors", "audioVae"];
/// The small-card settings: model parts swapped in from memory, flash attention, the picture decoded in tiles.
pub const SAFE_PAINT: [&str; 3] = ["--offload-to-cpu", "--diffusion-fa", "--vae-tiling"];

/// What to paint: the picture tool's or the chat box's ask.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub prompt: String,
    pub negative: String,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub seconds: Option<f64>,
    /// A start picture (img2img, or a clip's first frame).
    pub image: Option<String>,
    pub strength: Option<Value>,
    /// Reference pictures for edit models (at most four are used).
    pub refs: Vec<String>,
}

fn sd(cfg: &Value) -> &Value {
    js::at(cfg, &["painter", "sdcpp"]).unwrap_or(&Value::Null)
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().map(|x| js::string(Some(x))).collect()).unwrap_or_default()
}

/// String(n) for a setting that may be a number or text.
fn text(v: &Value) -> String {
    js::string(Some(v))
}

/// modelArgs: each model file with its flag. Err when one is missing, or none is set.
pub fn model_args(spec: &Value) -> Result<Vec<String>, String> {
    let mut args = vec![];
    for (key, flag) in FLAG {
        let Some(f) = get(spec, key).filter(|v| truthy(Some(v))) else { continue };
        let f = text(f);
        if !js::exists(Path::new(&f)) {
            return Err(format!("Painter model file is missing: {f}"));
        }
        args.push(flag.to_string());
        args.push(f);
    }
    if args.is_empty() {
        return Err("No painter model files are set in config.json.".into());
    }
    Ok(args)
}

/// snap: to a multiple of 16 within lo..hi, d when unset.
pub fn snap(n: Option<f64>, lo: f64, hi: f64, d: f64) -> f64 {
    let v = n.filter(|x| *x != 0.0 && !x.is_nan()).unwrap_or(d);
    (js::round(v / 16.0) * 16.0).max(lo).min(hi)
}

/// sizeFor: the picture's or clip's width and height.
pub fn size_for(kind: &str, width: Option<f64>, height: Option<f64>) -> (f64, f64) {
    let video = kind == "video";
    (snap(width, 256.0, if video { 1280.0 } else { 2048.0 }, if video { 832.0 } else { 1024.0 }), snap(height, 256.0, if video { 1280.0 } else { 2048.0 }, if video { 480.0 } else { 1024.0 }))
}

fn num_or(v: Option<&Value>, d: f64) -> f64 {
    if truthy(v) {
        js::number(v)
    } else {
        d
    }
}

/// framesFor: a clip's frame count for so many seconds.
pub fn frames_for(spec: &Value, seconds: Option<f64>) -> f64 {
    let fps = num_or(get(spec, "fps"), 16.0);
    let step = num_or(get(spec, "frameStep"), 4.0);
    let secs = seconds.filter(|s| *s != 0.0 && !s.is_nan()).unwrap_or(2.0);
    num_or(get(spec, "maxFrames"), 81.0).min((js::round((secs * fps) / step) * step + 1.0).max(17.0))
}

/// stepsFor: how many sampling steps a picture or clip takes.
pub fn steps_for(spec: &Value, kind: &str) -> f64 {
    let n = js::number(get(spec, "steps"));
    if n != 0.0 && !n.is_nan() {
        n
    } else if kind == "video" {
        10.0
    } else {
        8.0
    }
}

/// paintingAvailable: sd.cpp is the painter, with its program and a model set for this kind.
pub fn painting_available(cfg: &Value, kind: &str) -> bool {
    let s = sd(cfg);
    js::at(cfg, &["painter", "engine"]).and_then(Value::as_str) == Some("sdcpp") && truthy(get(s, "exe")) && truthy(get(s, kind))
}

/// tuning.js modelGB: the model files' size, in GB of 10^9 bytes.
pub fn model_gb(spec: &Value) -> f64 {
    let mut b = 0u64;
    for k in FILE_KEYS {
        if let Some(f) = get(spec, k).filter(|v| truthy(Some(v))) {
            b += std::fs::metadata(text(f)).map(|m| m.len()).unwrap_or(0);
        }
    }
    b as f64 / 1e9
}

/// tuning.js cardGB: the card's size, as set or as found at start.
pub fn card_gb(cfg: &Value) -> f64 {
    let a = js::number(get(cfg, "gpuVramGB"));
    if a != 0.0 && !a.is_nan() {
        return a;
    }
    let b = js::number(get(cfg, "cardGB"));
    if b != 0.0 && !b.is_nan() {
        b
    } else {
        0.0
    }
}

/// What paintFlags gives: the extra flags, whether the text encoder stays off the card, the picture size to use
/// when none is asked for, and which fit it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Flags {
    pub extra: Vec<String>,
    pub clip_on_cpu: bool,
    pub size: Option<f64>,
    pub fit: &'static str,
}

/// tuning.js paintFlags. `fit_broken` is Node's "a matched setting failed once" (in memory until a restart).
pub fn paint_flags(cfg: &Value, kind: &str, spec: &Value, gb: f64, files: f64, fit_broken: bool) -> Flags {
    let s = sd(cfg);
    let hand = get(spec, "extraArgs").filter(|v| truthy(Some(v))).or_else(|| get(s, "extraArgs").filter(|v| truthy(Some(v))));
    // spec.clipOnCpu ?? s.clipOnCpu
    let clip = get(spec, "clipOnCpu").filter(|v| !v.is_null()).or_else(|| get(s, "clipOnCpu").filter(|v| !v.is_null()));
    let safe_list: Vec<String> = SAFE_PAINT.iter().map(|x| x.to_string()).collect();
    let safe = Flags { extra: hand.map(|h| str_list(Some(h))).unwrap_or_else(|| safe_list.clone()), clip_on_cpu: truthy(clip), size: None, fit: "safe" };
    if hand.is_some() || cfg.get("pictureFit") != Some(&json!(true)) || fit_broken {
        return safe;
    }
    let video = kind == "video";
    if truthy(get(cfg, "sharedGraphics")) && gb == 0.0 {
        return Flags { extra: safe_list, clip_on_cpu: truthy(clip), size: if video { None } else { Some(768.0) }, fit: "shared" };
    }
    if gb == 0.0 {
        return safe;
    }
    if gb <= 8.0 {
        return Flags { extra: safe_list, clip_on_cpu: clip.map(|c| truthy(Some(c))).unwrap_or(true), size: if video { None } else { Some(768.0) }, fit: "small" };
    }
    if video || gb < 12.0 {
        return safe;
    }
    if files > 0.0 && files + 3.0 <= gb {
        return Flags { extra: vec!["--diffusion-fa".into()], clip_on_cpu: truthy(clip), size: None, fit: "big" };
    }
    Flags { extra: vec!["--offload-to-cpu".into(), "--diffusion-fa".into()], clip_on_cpu: truthy(clip), size: None, fit: "roomy" }
}

/// paintFlags with the card and files read as Node reads them.
pub fn flags_for(cfg: &Value, kind: &str, spec: &Value, fit_broken: bool) -> Flags {
    paint_flags(cfg, kind, spec, card_gb(cfg), model_gb(spec), fit_broken)
}

/// String(x) of a number as JavaScript writes it.
fn n(x: f64) -> String {
    js::num_text(x)
}

/// Number(strength) || 0.6, kept within 0.1..0.95.
fn strength_of(v: Option<&Value>) -> f64 {
    let x = js::number(v);
    let x = if x != 0.0 && !x.is_nan() { x } else { 0.6 };
    x.clamp(0.1, 0.95)
}

/// spec.cfg ?? (video ? 3.5 : 1.0)
fn cfg_scale(spec: &Value, video: bool) -> Value {
    get(spec, "cfg").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| js::num(if video { 3.5 } else { 1.0 }))
}

/// painter.js paint: sd-cli's arguments for one picture, edit or clip written to `out`, with the seed given
/// (Node picks Math.floor(Math.random() * 2^31)).
pub fn cli_args(cfg: &Value, kind: &str, ask: &Ask, out: &str, seed: u32, fit_broken: bool) -> Result<Vec<String>, String> {
    let s = sd(cfg);
    let spec = get(s, kind).cloned().unwrap_or(Value::Null);
    let flags = flags_for(cfg, kind, &spec, fit_broken);
    let pick = |x: Option<f64>| x.filter(|v| *v != 0.0 && !v.is_nan()).or(flags.size);
    let (w, h) = size_for(kind, pick(ask.width), pick(ask.height));
    let video = kind == "video";
    let mut args = str_list(get(s, "preArgs"));
    if video {
        args.extend(["-M".into(), "vid_gen".into()]);
    }
    args.extend(model_args(&spec)?);
    args.extend(["-p".into(), js::slice(&ask.prompt, 2000)]);
    if !ask.negative.is_empty() {
        args.extend(["-n".into(), js::slice(&ask.negative, 1000)]);
    } else if truthy(get(&spec, "negative")) {
        args.extend(["-n".into(), text(&spec["negative"])]);
    }
    args.extend(["-W".into(), n(w), "-H".into(), n(h), "--steps".into(), n(steps_for(&spec, kind)), "--cfg-scale".into(), text(&cfg_scale(&spec, video)), "-s".into(), seed.to_string(), "-o".into(), out.into()]);
    if video {
        args.extend(["--video-frames".into(), n(frames_for(&spec, ask.seconds))]);
        if truthy(get(&spec, "fps")) {
            args.extend(["--fps".into(), text(&spec["fps"])]);
        }
        if get(&spec, "flowShift") != Some(&json!(0)) {
            let fs = if truthy(get(&spec, "flowShift")) { text(&spec["flowShift"]) } else { "3".into() };
            args.extend(["--flow-shift".into(), fs]);
        }
        if truthy(get(&spec, "sampler")) {
            args.extend(["--sampling-method".into(), text(&spec["sampler"])]);
        }
        if let Some(i) = ask.image.as_ref().filter(|i| !i.is_empty()) {
            args.extend(["-i".into(), i.clone()]);
        }
    } else {
        if truthy(get(&spec, "flowShift")) {
            args.extend(["--flow-shift".into(), text(&spec["flowShift"])]);
        }
        if truthy(get(&spec, "sampler")) {
            args.extend(["--sampling-method".into(), text(&spec["sampler"])]);
        }
        if let Some(i) = ask.image.as_ref().filter(|i| !i.is_empty()) {
            args.extend(["-i".into(), i.clone(), "--strength".into(), n(strength_of(ask.strength.as_ref()))]);
        }
        for r in ask.refs.iter().take(4) {
            args.extend(["-r".into(), r.clone()]);
        }
    }
    args.extend(flags.extra.iter().cloned());
    if flags.clip_on_cpu {
        args.push("--clip-on-cpu".into());
    }
    Ok(args)
}

/// Where sd-cli writes: `<day>-<first 8 of a random id>.png` (or the clip format) in painterDir. `day` is the UTC
/// date, YYYY-MM-DD.
pub fn out_file(cfg: &Value, kind: &str, day: &str, id: &str) -> String {
    let s = sd(cfg);
    let ext = if kind != "video" { "png".to_string() } else if truthy(get(s, "videoFormat")) { text(&s["videoFormat"]) } else { "webm".to_string() };
    js::ps(&Path::new(&js::string_or_empty(get(cfg, "painterDir"))).join(format!("{day}-{}.{ext}", js::slice(id, 8))))
}

/// The start-up line Bob saves to sd-server-args.txt: the program and each argument, quoted when it holds a space.
pub fn args_line(exe: &str, args: &[String]) -> String {
    let q = |a: &str| if a.chars().any(js::is_js_space) { format!("\"{a}\"") } else { a.to_string() };
    std::iter::once(q(exe)).chain(args.iter().map(|a| q(a))).collect::<Vec<_>>().join(" ") + "\n"
}

/// PainterServer.serverExe: painter.sdcpp.serverExe (when it is there), else sd-server beside sd-cli; None when
/// sd-server is switched off or missing.
pub fn server_exe(cfg: &Value) -> Option<String> {
    let s = sd(cfg);
    if get(s, "server") == Some(&json!(false)) {
        return None;
    }
    if let Some(e) = get(s, "serverExe").filter(|v| truthy(Some(v))) {
        let e = text(e);
        return js::exists(Path::new(&e)).then_some(e);
    }
    let exe = get(s, "exe").filter(|v| truthy(Some(v)))?;
    let dir = Path::new(&text(exe)).parent().map(Path::to_path_buf).unwrap_or_default();
    ["sd-server.exe", "sd-server"].iter().map(|n| dir.join(n)).find(|p| js::exists(p)).map(|p| js::ps(&p))
}

/// PainterServer.buildArgs: sd-server's arguments for this kind of model, listening on `port`.
pub fn server_args(cfg: &Value, kind: &str, port: u16, fit_broken: bool) -> Result<Vec<String>, String> {
    let s = sd(cfg);
    let spec = get(s, kind).filter(|v| truthy(Some(v))).cloned().ok_or_else(|| format!("No {kind} model is set for the painter."))?;
    let flags = flags_for(cfg, kind, &spec, fit_broken);
    let mut args = str_list(get(s, "serverPreArgs"));
    args.extend(model_args(&spec)?);
    args.extend(flags.extra.iter().filter(|a| *a != "-M" && *a != "vid_gen").cloned());
    if flags.clip_on_cpu {
        args.push("--clip-on-cpu".into());
    }
    args.extend(str_list(get(s, "serverArgs")));
    args.extend(["--listen-ip".into(), "127.0.0.1".into(), "--listen-port".into(), port.to_string()]);
    Ok(args)
}

/// PainterServer.requestFor: the body for sd-server's /sdcpp/v1/img_gen or vid_gen. Pictures named in the ask are
/// read and sent as base64 (`read` gives a file's bytes).
pub fn request_for(cfg: &Value, kind: &str, ask: &Ask, seed: u32, fit_broken: bool, read: &dyn Fn(&str) -> Vec<u8>) -> Value {
    let s = sd(cfg);
    let spec = get(s, kind).cloned().unwrap_or(Value::Null);
    let video = kind == "video";
    let flags = flags_for(cfg, kind, &spec, fit_broken);
    let pick = |x: Option<f64>| x.filter(|v| *v != 0.0 && !v.is_nan()).or(flags.size);
    let (w, h) = size_for(kind, pick(ask.width), pick(ask.height));
    let b64 = |f: &str| crate::voice::base64(&read(f));
    let neg = if !ask.negative.is_empty() { js::slice(&ask.negative, 1000) } else if truthy(get(&spec, "negative")) { text(&spec["negative"]) } else { String::new() };
    let mut sample = Map::new();
    sample.insert("sample_steps".into(), js::num(steps_for(&spec, kind)));
    sample.insert("guidance".into(), json!({ "txt_cfg": cfg_scale(&spec, video) }));
    if truthy(get(&spec, "sampler")) {
        sample.insert("sample_method".into(), spec["sampler"].clone());
    }
    let shift = if video { get(&spec, "flowShift") != Some(&json!(0)) } else { truthy(get(&spec, "flowShift")) };
    if shift {
        sample.insert("flow_shift".into(), if truthy(get(&spec, "flowShift")) { spec["flowShift"].clone() } else { json!(3) });
    }
    let mut body = json!({
        "prompt": js::slice(&ask.prompt, 2000), "negative_prompt": neg,
        "width": js::num(w), "height": js::num(h), "seed": seed,
        "sample_params": sample,
        "vae_tiling_params": { "enabled": flags.extra.iter().any(|a| a == "--vae-tiling") },
        "preview": "none",
    });
    let image = ask.image.as_ref().filter(|i| !i.is_empty());
    if video {
        body["video_frames"] = js::num(frames_for(&spec, ask.seconds));
        if truthy(get(&spec, "fps")) {
            body["fps"] = spec["fps"].clone();
        }
        if let Some(i) = image {
            body["init_image"] = json!(b64(i));
        }
        body["output_format"] = if truthy(get(s, "videoFormat")) { s["videoFormat"].clone() } else { json!("webm") };
    } else {
        body["batch_count"] = json!(1);
        body["output_format"] = json!("png");
        if let Some(i) = image {
            body["init_image"] = json!(b64(i));
            body["strength"] = js::num(strength_of(ask.strength.as_ref()));
        }
        let r: Vec<Value> = ask.refs.iter().take(4).map(|f| json!(b64(f))).collect();
        if !r.is_empty() {
            body["ref_images"] = Value::Array(r);
        }
    }
    body
}

/// checkOutput: a made file counts only when it is there, not empty, and the right kind (PNG or WebP for a picture;
/// WebM, WebP or AVI for a clip).
pub fn check_output(first: &[u8], kind: &str) -> Result<(), String> {
    if first.is_empty() {
        return Err("the file is empty".into());
    }
    let png = first.len() >= 8 && first[..8] == [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    let webm = first.len() >= 4 && first[..4] == [0x1a, 0x45, 0xdf, 0xa3];
    let riff = first.len() >= 4 && &first[..4] == b"RIFF";
    let webp = riff && first.get(8..12) == Some(b"WEBP".as_slice());
    let avi = riff && first.get(8..11) == Some(b"AVI".as_slice());
    let ok = if kind == "video" { webm || webp || avi } else { png || webp };
    if ok {
        Ok(())
    } else {
        Err(format!("it isn't a {} file", if kind == "video" { "video" } else { "picture" }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_are_checked_by_their_first_bytes() {
        assert!(check_output(b"\x89PNG\r\n\x1a\nrest", "image").is_ok());
        assert!(check_output(b"RIFF0000WEBPVP8 ", "image").is_ok());
        assert!(check_output(b"RIFF0000AVI LIST", "video").is_ok());
        assert_eq!(check_output(b"RIFF0000AVI LIST", "image"), Err("it isn't a picture file".into()));
        assert_eq!(check_output(b"", "video"), Err("the file is empty".into()));
        assert!(check_output(&[0x1a, 0x45, 0xdf, 0xa3, 1], "video").is_ok());
    }

    #[test]
    fn sizes_snap_to_sixteen() {
        assert_eq!(size_for("image", None, None), (1024.0, 1024.0));
        assert_eq!(size_for("video", None, None), (832.0, 480.0));
        assert_eq!(size_for("image", Some(1000.0), Some(90000.0)), (1008.0, 2048.0));
        assert_eq!(size_for("video", Some(100.0), Some(1500.0)), (256.0, 1280.0));
    }
}
