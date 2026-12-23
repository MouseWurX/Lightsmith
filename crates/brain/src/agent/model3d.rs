//! Pictures to 3D (Settings, Pictures to 3D): the make_3d_model tool (model3d.js model3dTool). TRELLIS.2 (Microsoft,
//! MIT) turns a picture of one object into a textured 3D model (GLB) that opens in the 3D viewer. It runs in the 3D
//! workshop's private Python (set up by workshop.rs) through Bob's runner script, offline, and needs an NVIDIA card.

use crate::js;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn dir_of(cfg: &Value, key: &str) -> Option<PathBuf> {
    cfg.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from)
}

fn is_picture(p: &Path) -> bool {
    let s = p.to_string_lossy().to_lowercase();
    [".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| s.ends_with(e))
}

/// model3d.js findPicture: a name or path of something made or attached, inside the painter folder or Bob's inn
/// (never outside them).
pub fn find_picture(cfg: &Value, reference: &str) -> Option<PathBuf> {
    let r = reference.trim();
    let r = r.strip_prefix("/images/").unwrap_or(r);
    if r.is_empty() {
        return None;
    }
    let roots: Vec<PathBuf> = ["painterDir", "innDir"].iter().filter_map(|k| dir_of(cfg, k)).map(|d| js::resolve(&d)).collect();
    let tries: Vec<PathBuf> = if Path::new(r).is_absolute() {
        vec![js::resolve(Path::new(r))]
    } else {
        let decoded = crate::files::decode_uri_component(r).unwrap_or_else(|| r.to_string());
        roots.iter().map(|d| js::resolve(&d.join(&decoded))).collect()
    };
    tries.into_iter().find(|t| is_picture(t) && roots.iter().any(|d| t == d || t.starts_with(d)) && t.is_file())
}

/// model3d.js slug.
fn slug(t: &str) -> String {
    let s = regex::Regex::new(r"[^a-z0-9]+").unwrap().replace_all(&t.to_lowercase(), "-").trim_matches('-').to_string();
    let s = js::slice(&s, 40);
    if s.is_empty() { "model".into() } else { s }
}

/// The model's title (the picture's name when none is given) and the GLB it goes into in the painter folder.
pub fn out_for(painter_dir: &Path, title: Option<&str>, img: &Path, now: f64, rand: &str) -> (String, PathBuf) {
    let t = js::slice(&title.unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" "), 80);
    let t = if t.is_empty() { img.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { t };
    let file = painter_dir.join(format!("{}-{}-{rand}.glb", js::slice(&js::iso_time(now), 10), slug(&t)));
    (t, file)
}

/// What the runner said on one line: progress (n, total, words), the model it made, or its memory peak.
#[derive(Debug, PartialEq)]
pub enum Said {
    Progress(u32, u32, String),
    Done(String),
    Peak(f64),
}

pub fn read_line(l: &str) -> Option<Said> {
    let l = l.trim();
    if let Some(c) = regex::Regex::new(r"^PROGRESS (\d+)/(\d+) (.*)$").unwrap().captures(l) {
        return Some(Said::Progress(c[1].parse().ok()?, c[2].parse().ok()?, c[3].to_string()));
    }
    if let Some(d) = l.strip_prefix("DONE ") {
        return Some(Said::Done(d.trim().to_string()));
    }
    regex::Regex::new(r"^PEAK_GB ([\d.]+)").unwrap().captures(l).and_then(|c| c[1].parse().ok()).map(Said::Peak)
}

/// The job the runner reads on its input (model3d.js makeModel3d).
pub fn job(image: &Path, out: &Path, models: &Path, code: &Path, best: bool, seed: u32) -> String {
    json!({ "action": "make", "image": js::ps(image), "out": js::ps(out), "models": js::ps(models), "code": js::ps(code), "quality": if best { "best" } else { "fast" }, "seed": seed }).to_string()
}

/// The 3D workshop's folders: (workshop, models).
pub fn dirs(cfg: &Value) -> (PathBuf, PathBuf) {
    let agent = dir_of(cfg, "agentDir").unwrap_or_default();
    let models = dir_of(cfg, "bobModelsDir").unwrap_or_else(|| agent.join("models")).join("3d");
    (agent.join("3d-workshop"), models)
}

/// Runs the runner to its end: each line goes to `on_line`; Err is the words for a failed run.
pub fn run(python: &str, runner: &str, input: &str, env: &BTreeMap<String, String>, cut: &std::sync::Arc<crate::outside::Cut>, on_line: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut pending = String::new();
    let run = crate::runner::StreamRun { cwd: None, env, input: input.as_bytes(), cut, keep: 4000 };
    let exe = Path::new(python).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let r = crate::runner::stream(python, &[runner.to_string()], &run, &mut |t| {
        pending.push_str(t);
        while let Some(i) = pending.find(['\n', '\r']) {
            let line: String = pending.drain(..=i).collect();
            if !line.trim().is_empty() {
                on_line(line.trim());
            }
        }
    })
    .map_err(|e| format!("Couldn't start {exe} ({e})."))?;
    if !pending.trim().is_empty() {
        on_line(pending.trim());
    }
    if cut.is_cut() {
        return Err("Stopped.".into());
    }
    match r.code {
        Some(0) => Ok(()),
        c => Err(format!("{exe} failed (code {}): {}", c.map_or("null".into(), |c| c.to_string()), crate::runner::tail(&r.tail, 500))),
    }
}

/// The tool's answer once the model is made.
pub fn made_words(title: &str, img: &Path, secs: u64, kb: u64, best: bool, who: &str, file: &str) -> String {
    format!(
        "Made the 3D model \"{title}\" from {} in {secs} s ({kb} KB GLB, {} quality). It shows in the 3D viewer in the side panel, where {who} can turn and zoom it. The file is {file}; Blender, Windows 3D Viewer and most game engines open it. Tell them in one or two short lines; if they want to print it, say a slicer can import the GLB, or you can try again with best quality.",
        img.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        if best { "best" } else { "fast" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_found_only_in_the_apps_folders() {
        let root = std::env::temp_dir().join(format!("ls-model3d-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (painter, inn) = (root.join("painter"), root.join("inn"));
        std::fs::create_dir_all(&painter).unwrap();
        std::fs::create_dir_all(&inn).unwrap();
        std::fs::write(painter.join("cat toy.png"), b"x").unwrap();
        std::fs::write(root.join("outside.png"), b"x").unwrap();
        let cfg = json!({ "painterDir": js::ps(&painter), "innDir": js::ps(&inn) });
        assert_eq!(find_picture(&cfg, "/images/cat%20toy.png"), Some(js::resolve(&painter.join("cat toy.png"))));
        assert_eq!(find_picture(&cfg, &js::ps(&root.join("outside.png"))), None);
        assert_eq!(find_picture(&cfg, "../outside.png"), None);
        assert_eq!(find_picture(&cfg, "cat toy.txt"), None);
        let (t, out) = out_for(&painter, None, &painter.join("cat toy.png"), 1_773_480_000_000.0, "a1b2c3");
        assert_eq!(t, "cat toy");
        assert!(out.ends_with("2026-03-14-cat-toy-a1b2c3.glb"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_runners_lines_are_read() {
        assert_eq!(read_line("PROGRESS 2/5 shape"), Some(Said::Progress(2, 5, "shape".into())));
        assert_eq!(read_line("DONE /x/y.glb "), Some(Said::Done("/x/y.glb".into())));
        assert_eq!(read_line("PEAK_GB 11.5"), Some(Said::Peak(11.5)));
        assert_eq!(read_line("loading"), None);
    }
}
