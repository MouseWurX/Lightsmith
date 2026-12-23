//! 3D parts (Settings, 3D parts): the make_3d_part tool (parts3d.js). The model writes the part as an OpenSCAD
//! recipe (cubes, cylinders, holes, measurements in millimetres) and OpenSCAD (GPL-2.0, openscad.org) turns it into an
//! exact STL file. The recipe is kept beside the STL (a .scad file) so it can be changed later, and the chat shows
//! the part in the side panel's 3D viewer.
//!
//! What a recipe can't do: OpenSCAD can't run programs or go online, and recipes that read other files (import,
//! surface, include, use) are refused, so a recipe only ever sees itself. It runs in an empty folder of its own, for
//! at most two minutes, and only the STL comes out. Finding OpenSCAD is setup.rs find_openscad.

use crate::js;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const MAX_SCAD: usize = 30000;
pub const SCAD_SECONDS: u64 = 120;
const MAX_STL: u64 = 200 * 1024 * 1024;

/// parts3d.js cleanScad: the recipe tidied and checked. Err is a plain message the model can act on.
pub fn clean_scad(code: &str) -> Result<String, String> {
    let s = code.replace("\r\n", "\n").replace('\r', "\n");
    let s = s.trim();
    let fence = regex::Regex::new(r"(?i)^```\s*(?:openscad|scad)?\s*\n?").unwrap();
    let s = fence.replace(s, "").into_owned();
    let end = regex::Regex::new(r"\n?```\s*$").unwrap();
    let s = end.replace(&s, "").trim().to_string();
    if s.is_empty() {
        return Err("The recipe was empty. Write the part in OpenSCAD, for example: cube([20, 10, 5]);".into());
    }
    let n = js::len16(&s);
    if n > MAX_SCAD {
        return Err(format!("That recipe is {n} characters; up to {MAX_SCAD}. Use loops and modules instead of listing every point."));
    }
    let bare = regex::Regex::new(r"/\*[\s\S]*?\*/").unwrap().replace_all(&s, " ").into_owned();
    let bare = regex::Regex::new(r"//[^\n]*").unwrap().replace_all(&bare, " ").into_owned();
    let bare = regex::Regex::new(r#""(?:[^"\\\n]|\\.)*""#).unwrap().replace_all(&bare, "\"\"").into_owned();
    if regex::Regex::new(r"(^|[^\w$])(import|surface)\s*\(").unwrap().is_match(&bare) {
        return Err("Recipes can't read other files (import or surface), so I won't run that one. Make the shape from cubes, cylinders, spheres, polygons and polyhedrons instead.".into());
    }
    if regex::Regex::new(r"(^|\n)\s*(include|use)\s*<").unwrap().is_match(&bare) {
        return Err("Recipes can't pull in other files (include or use), so I won't run that one. Put everything the part needs in this one recipe.".into());
    }
    if !bare.contains(';') && !bare.contains('}') {
        return Err("That doesn't look like an OpenSCAD recipe. Each shape ends with a semicolon, for example: cylinder(h = 10, d = 6);".into());
    }
    Ok(s)
}

/// parts3d.js scadProblems: OpenSCAD's own messages, cut to the lines that say what's wrong.
pub fn scad_problems(text: &str) -> String {
    let lines: Vec<&str> = text.split(['\n', '\r']).map(str::trim).filter(|l| !l.is_empty()).collect();
    let re = regex::Regex::new(r"(?i)^(ERROR|WARNING|TRACE)\b|Parser error|syntax error|top level object is empty|Current top level").unwrap();
    let bad: Vec<&str> = lines.iter().copied().filter(|l| re.is_match(l)).collect();
    let pick = if bad.is_empty() { lines[lines.len().saturating_sub(6)..].to_vec() } else { bad };
    js::slice(&pick.into_iter().take(8).collect::<Vec<_>>().join("\n"), 1500)
}

/// parts3d.js slug.
fn slug(t: &str) -> String {
    let s = regex::Regex::new(r"[^a-z0-9]+").unwrap().replace_all(&t.to_lowercase(), "-").trim_matches('-').to_string();
    let s = js::slice(&s, 40);
    if s.is_empty() { "part".into() } else { s }
}

/// parts3d.js wantsManifold: OpenSCAD 2024 and after has the faster Manifold maker; 2021.01 doesn't know the switch.
pub fn wants_manifold(version: &str) -> bool {
    regex::Regex::new(r"(\d{4})\.(\d{2})").unwrap().captures(version).and_then(|c| c[1].parse::<u32>().ok()).is_some_and(|y| y >= 2024)
}

/// One OpenSCAD run: its exit code (None when stopped), what it printed, and whether the time ran out.
pub struct Ran {
    pub code: Option<i32>,
    pub out: String,
    pub timed_out: bool,
}

/// Starts OpenSCAD in `cwd` with no keys from the app's environment (parts3d.js runProgram), stopping it when `stop`
/// is set or `seconds` pass. Err is the words for a program that wouldn't start.
pub fn run_program(exe: &str, args: &[String], cwd: &Path, stop: &AtomicBool, seconds: u64, path: &str, system_root: Option<&str>) -> Result<Ran, String> {
    let dir = js::ps(cwd);
    let mut env: BTreeMap<String, String> = [("PATH", path), ("HOME", &dir), ("TMP", &dir), ("TEMP", &dir), ("USERPROFILE", &dir), ("APPIMAGE_EXTRACT_AND_RUN", "1")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    if let Some(r) = system_root {
        env.insert("SystemRoot".into(), r.into());
    }
    let cut = crate::outside::Cut::new();
    let done = AtomicBool::new(false);
    let timed_out = AtomicBool::new(false);
    let mut out = String::new();
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            let began = Instant::now();
            while !done.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) {
                    cut.cut();
                    break;
                }
                if began.elapsed() > Duration::from_secs(seconds) {
                    timed_out.store(true, Ordering::SeqCst);
                    cut.cut();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let run = crate::runner::StreamRun { cwd: Some(cwd), env: &env, input: &[], cut: &cut, keep: 32000 };
        let r = crate::runner::stream(exe, args, &run, &mut |t| out.push_str(t));
        done.store(true, Ordering::SeqCst);
        r
    });
    let r = r.map_err(|e| format!("OpenSCAD wouldn't start: {e}"))?;
    if stop.load(Ordering::SeqCst) {
        return Err("Stopped.".into());
    }
    Ok(Ran { code: r.code, out: if out.is_empty() { r.tail } else { out }, timed_out: timed_out.load(Ordering::SeqCst) })
}

/// What a made part left: the STL's size and OpenSCAD's warnings.
pub struct Part {
    pub bytes: u64,
    pub notes: String,
}

/// parts3d.js makeStl: recipe in, STL out, in an empty folder of its own. `run` starts the program (tests pass a fake).
pub fn make_stl(scad: &str, out_file: &Path, manifold: bool, pre: &[String], run: &mut dyn FnMut(&[String], &Path) -> Result<Ran, String>) -> Result<Part, String> {
    let bx = std::env::temp_dir().join(format!("lightsmith-scad-{}", crate::agent::live::random_bytes(6).iter().map(|b| format!("{b:02x}")).collect::<String>()));
    std::fs::create_dir_all(&bx).map_err(|e| e.to_string())?;
    let r = (|| {
        let src = bx.join("part.scad");
        let out = bx.join("part.stl");
        std::fs::write(&src, scad).map_err(|e| e.to_string())?;
        let mut args: Vec<String> = pre.to_vec();
        args.extend(["-o".into(), js::ps(&out), "--export-format".into(), "binstl".into()]);
        if manifold {
            args.push("--backend=manifold".into());
        }
        args.push(js::ps(&src));
        let r = run(&args, &bx)?;
        if r.timed_out {
            return Err(format!("OpenSCAD took longer than {SCAD_SECONDS} seconds, so I stopped it. Make the part simpler: fewer, larger steps ($fn under 100) or smaller loops."));
        }
        let made = std::fs::metadata(&out).ok().filter(|m| m.is_file()).map_or(0, |m| m.len());
        if r.code != Some(0) || made == 0 {
            let why = scad_problems(&r.out);
            return Err(format!("OpenSCAD couldn't make the part{}", if why.is_empty() { ".".into() } else { format!(":\n{why}") }));
        }
        if made > MAX_STL {
            return Err("The part came out over 200 MB. Make it simpler (a smaller $fn) and try again.".into());
        }
        if let Some(d) = out_file.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&out, out_file).map_err(|e| e.to_string())?;
        let notes: Vec<&str> = r.out.lines().filter(|l| l.trim_start().starts_with("WARNING")).take(4).collect();
        Ok(Part { bytes: made, notes: js::slice(&notes.join("\n"), 600) })
    })();
    let _ = std::fs::remove_dir_all(&bx);
    r
}

/// parts3d.js openscadVersion: "OpenSCAD version 2021.01", asked once per program and kept.
pub fn version(exe: &str, ask: impl FnOnce() -> String) -> String {
    static SEEN: std::sync::Mutex<BTreeMap<String, String>> = std::sync::Mutex::new(BTreeMap::new());
    if let Some(v) = SEEN.lock().unwrap().get(exe) {
        return v.clone();
    }
    let v = ask();
    SEEN.lock().unwrap().insert(exe.to_string(), v.clone());
    v
}

/// The files a part is kept in: `<painter folder>/<day>-<name>-<6 hex>.scad` and `.stl`, and the part's title.
pub fn files_for(painter_dir: &Path, title: Option<&str>, now: f64, rand: &str) -> (String, PathBuf, PathBuf) {
    let t = js::slice(&title.unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" "), 80);
    let t = if t.is_empty() { "Part".to_string() } else { t };
    let name = format!("{}-{}-{rand}", js::slice(&js::iso_time(now), 10), slug(&t));
    (t, painter_dir.join(format!("{name}.scad")), painter_dir.join(format!("{name}.stl")))
}

/// The recipe file: the part's title and how to change it, then the recipe.
pub fn scad_file_text(title: &str, code: &str) -> String {
    format!("// {}\n// Made with OpenSCAD in Lightsmith. Open this file in OpenSCAD to change it by hand.\n{code}\n", title.replace('\n', " "))
}

/// The tool's answer once the part is made.
pub fn made_words(title: &str, part: &Part, who: &str, stl: &Path, scad: &Path) -> String {
    let kb = js::round(part.bytes as f64 / 1024.0).max(1.0);
    let said = if part.notes.is_empty() { String::new() } else { format!(" OpenSCAD said: {}", js::slice(&part.notes, 300)) };
    format!(
        "Made the part \"{title}\" ({} KB STL). It shows in the 3D viewer in the side panel, where {who} can turn and zoom it. The STL is {}; its recipe is kept in {}.{said} Tell them in one or two short lines what you made and its main sizes; don't paste the recipe unless asked.",
        js::num_text(kb),
        js::ps(stl),
        js::ps(scad)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipes_are_checked_before_they_run() {
        assert_eq!(clean_scad("```openscad\ncube([20, 10, 5]);\n```").unwrap(), "cube([20, 10, 5]);");
        assert!(clean_scad("  ").unwrap_err().starts_with("The recipe was empty"));
        assert!(clean_scad("import(\"x.stl\");").unwrap_err().contains("import or surface"));
        assert!(clean_scad("include <lib.scad>\ncube(1);").unwrap_err().contains("include or use"));
        // Words in a comment or a string are not a recipe reading a file.
        assert!(clean_scad("// import(\"x\")\ntext(\"use <a>\");").is_ok());
        assert!(clean_scad("hello there").unwrap_err().contains("doesn't look like"));
        assert!(clean_scad(&"a".repeat(MAX_SCAD + 1)).unwrap_err().contains("up to 30000"));
    }

    #[test]
    fn openscads_words_are_cut_to_the_problem() {
        assert_eq!(scad_problems("Compiling\nERROR: Parser error in line 3\nDone"), "ERROR: Parser error in line 3");
        assert_eq!(scad_problems("a\nb"), "a\nb");
        assert!(wants_manifold("OpenSCAD version 2025.03.01"));
        assert!(!wants_manifold("OpenSCAD version 2021.01"));
    }

    #[test]
    fn a_part_is_made_in_a_folder_of_its_own() {
        let dir = std::env::temp_dir().join(format!("ls-parts3d-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (t, scad, stl) = files_for(&dir, Some("  Shelf   bracket "), 1_773_480_000_000.0, "abc123");
        assert_eq!(t, "Shelf bracket");
        assert!(stl.ends_with("2026-03-14-shelf-bracket-abc123.stl") && scad.ends_with("2026-03-14-shelf-bracket-abc123.scad"));
        let mut asked = Vec::new();
        let part = make_stl("cube(1);", &stl, true, &[], &mut |args, cwd| {
            asked = args.to_vec();
            std::fs::write(cwd.join("part.stl"), vec![0u8; 3000]).unwrap();
            Ok(Ran { code: Some(0), out: "WARNING: small\nok".into(), timed_out: false })
        })
        .unwrap();
        assert_eq!((part.bytes, part.notes.as_str()), (3000, "WARNING: small"));
        assert!(asked.contains(&"--backend=manifold".to_string()) && asked.contains(&"binstl".to_string()));
        assert_eq!(std::fs::metadata(&stl).unwrap().len(), 3000);
        let e = make_stl("cube(1);", &stl, false, &[], &mut |_, _| Ok(Ran { code: Some(1), out: "ERROR: bad".into(), timed_out: false })).err().unwrap();
        assert_eq!(e, "OpenSCAD couldn't make the part:\nERROR: bad");
        let e = make_stl("cube(1);", &stl, false, &[], &mut |_, _| Ok(Ran { code: None, out: String::new(), timed_out: true })).err().unwrap();
        assert!(e.starts_with("OpenSCAD took longer than 120 seconds"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
