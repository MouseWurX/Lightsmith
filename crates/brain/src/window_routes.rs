// Small routes the window calls that no other part of the brain answers:
//   GET  /api/look         the theme as plain values, for the cube and Quick view (Bob's look-colours.js lookFor)
//   GET  /api/downloads    the model downloads (models.js downloadsView), for the Activity page and Settings
//   POST /api/pick-folder  the computer's own folder picker (pick-folder.js), for "Browse" buttons
//
// /api/look answers Lightsmith's own themes (crates/ui/src/tokens.rs and crates/ui/src/themes.rs), not Bob's: the cube and Quick
// view must match the window that draws them. The colour values here are the same as tokens.rs; the test below pins
// them, so a change there shows up here.

use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::time::Duration;

// ---------------------------------------------------------------- GET /api/look

/// Lightsmith's own themes, in the colour keys Bob's custom themes use (bg, panel, card, line, text, muted, accent,
/// onAccent, good, warn, bad).
const THEMES: &[(&str, [&str; 11])] = &[
    ("dark", ["#111316", "#181b1f", "#20242a", "#2e333a", "#e8eaed", "#9aa1ab", "#e0a84e", "#1a1408", "#4cb782", "#e0a84e", "#e5605b"]),
    ("light", ["#f6f6f4", "#ffffff", "#efefec", "#d9d9d4", "#1c1d1f", "#62666d", "#8f5e12", "#ffffff", "#23845a", "#9a6512", "#c23b36"]),
    ("hc-dark", ["#000000", "#0a0a0a", "#1a1a1a", "#bdbdbd", "#ffffff", "#d6d6d6", "#ffc94d", "#000000", "#5ee0a0", "#ffc94d", "#ff7a73"]),
    ("hc-light", ["#ffffff", "#ffffff", "#f0f0f0", "#1a1a1a", "#000000", "#2e2e2e", "#6b4200", "#ffffff", "#0b5e38", "#6b4200", "#9e1b16"]),
];
const KEYS: [&str; 11] = ["bg", "panel", "card", "line", "text", "muted", "accent", "onAccent", "good", "warn", "bad"];
/// The fonts the window knows (Bob's public/themes.js FONTS keys).
const FONTS: &[&str] = &["system", "plex", "mono", "serif", "rounded"];

fn is_hex(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Relative luminance of "#rrggbb" (WCAG), as tokens.rs works it out.
fn luminance(c: &str) -> f64 {
    let n = u32::from_str_radix(&c[1..], 16).unwrap_or(0);
    let ch = |v: u32| {
        let s = v as f64 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch((n >> 16) & 255) + 0.7152 * ch((n >> 8) & 255) + 0.0722 * ch(n & 255)
}

fn built_in(id: &str) -> Map<String, Value> {
    let row = THEMES.iter().find(|(t, _)| *t == id).unwrap_or(&THEMES[0]);
    KEYS.iter().zip(row.1.iter()).map(|(k, v)| (k.to_string(), json!(v))).collect()
}

/// Bob's theme ids read as the nearest of Lightsmith's (themes.rs from_bob): his light ones as Light.
fn from_bob(id: &str) -> &str {
    match id {
        "homestead" | "sandbar" | "longthaw" | "drydock" => "light",
        "light" | "hc-dark" | "hc-light" => id,
        _ => "dark",
    }
}

/// lookFor: { theme, colors, cube, font, radius, still }. "System" follows the computer's light or dark preference in
/// the window; the brain can't see it, so it answers Dark (the window's own default) for it.
pub fn look_for(style: &Value) -> Value {
    let id = style.get("theme").and_then(Value::as_str).unwrap_or("system");
    let custom = style.get("custom").and_then(Value::as_array).and_then(|l| l.iter().find(|t| t["id"] == json!(id)));
    let colors = match custom {
        Some(t) => {
            let own = |k: &str| t["colors"].get(k).and_then(Value::as_str).filter(|c| is_hex(c)).map(str::to_lowercase);
            let dark = own("bg").map(|b| luminance(&b) < 0.4).unwrap_or(true);
            let mut c = built_in(if dark { "dark" } else { "light" });
            for k in KEYS {
                if let Some(v) = own(k) {
                    c.insert(k.into(), json!(v));
                }
            }
            c
        }
        None => built_in(from_bob(id)),
    };
    let font = style.get("font").and_then(Value::as_str).filter(|f| FONTS.contains(f)).unwrap_or("system");
    let accent = colors["accent"].clone();
    json!({
        "theme": id,
        "colors": colors,
        "cube": accent,
        "font": font,
        "radius": crate::js::num(8.0),
        "still": style.get("motion").and_then(Value::as_str).unwrap_or("on") == "off",
    })
}

/// GET /api/look.
pub fn get_look(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    Reply::ok(look_for(cfg.get("style").unwrap_or(&Value::Null)))
}

// ---------------------------------------------------------------- GET /api/downloads

/// GET /api/downloads: the model shop's list, as the downloads event carries it.
pub fn get_downloads(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(Value::Array(b.shop().view()))
}

// ---------------------------------------------------------------- POST /api/pick-folder

/// The picker's title for each purpose (pick-folder.js TITLES).
fn title(purpose: &str) -> &'static str {
    match purpose {
        "save" => "Pick the folder to save pictures, clips, songs and sounds in",
        "home" => "Pick the folder Lightsmith keeps its things in (an empty or new folder)",
        "bundle" => "Pick where to save the help bundle",
        "backup" => "Pick where to save the backup",
        "send" => "Pick the folder to send",
        _ => "Pick a project folder",
    }
}

/// Whether a program is on this computer's PATH (as the Run Hand looks it up).
fn on_path(m: &crate::Machine, prog: &str) -> bool {
    let key = m.env.keys().find(|k| k.eq_ignore_ascii_case("PATH")).cloned().unwrap_or_else(|| "PATH".into());
    let delim = if m.os() == "win" { ';' } else { ':' };
    m.env(&key).unwrap_or("").split(delim).filter(|d| !d.is_empty()).any(|d| (m.outside_exists)(&std::path::Path::new(d).join(prog)))
}

/// pick-folder.js pickFolder: Windows' FolderBrowserDialog on top of the window, the Mac's "choose folder", or zenity
/// or kdialog on Linux. Ok("") when the person cancels. The title is fixed text, never anything typed.
pub fn pick_folder(b: &Brain, purpose: &str) -> Result<String, String> {
    let m = &b.machine;
    let t = title(purpose);
    let new_folder = matches!(purpose, "save" | "bundle" | "home" | "backup");
    let wait = Duration::from_secs(600);
    let run = |file: &str, args: Vec<String>| b.outside.run(file, &args, wait);
    match m.os() {
        "win" => {
            let script = [
                "[Console]::OutputEncoding = [Text.Encoding]::UTF8".to_string(),
                "Add-Type -AssemblyName System.Windows.Forms".into(),
                "Add-Type -AssemblyName System.Drawing".into(),
                "$owner = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true; ShowInTaskbar = $false; StartPosition = 'Manual'; Location = New-Object System.Drawing.Point(-32000, -32000); Size = New-Object System.Drawing.Size(1, 1) }".into(),
                "$owner.Show()".into(),
                "$owner.Activate()".into(),
                "$d = New-Object System.Windows.Forms.FolderBrowserDialog".into(),
                format!("$d.Description = '{t}'"),
                format!("$d.ShowNewFolderButton = ${}", if new_folder { "true" } else { "false" }),
                "if ($d.ShowDialog($owner) -eq 'OK') { [Console]::Out.Write($d.SelectedPath) }".into(),
                "$owner.Dispose()".into(),
            ]
            .join("; ");
            let args = ["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", &script].iter().map(|s| s.to_string()).collect();
            run("powershell.exe", args).map(|o| js::trim(&o).to_string()).ok_or_else(|| "The Windows folder picker didn't open. Type the folder instead.".into())
        }
        "mac" => {
            // Cancel is an error from osascript (-128): no folder, not a failure.
            let args = vec!["-e".to_string(), format!("POSIX path of (choose folder with prompt \"{t}\")")];
            Ok(run("/usr/bin/osascript", args).map(|o| {
                let p = js::trim(&o).to_string();
                if p.len() > 1 {
                    p.trim_end_matches('/').to_string()
                } else {
                    p
                }
            })
            .unwrap_or_default())
        }
        _ => {
            let home = m.home_dir.display().to_string();
            if on_path(m, "zenity") {
                Ok(run("zenity", ["--file-selection", "--directory", "--title", t].iter().map(|s| s.to_string()).collect()).map(|o| js::trim(&o).to_string()).unwrap_or_default())
            } else if on_path(m, "kdialog") {
                Ok(run("kdialog", vec!["--getexistingdirectory".into(), if home.is_empty() { "/".into() } else { home }]).map(|o| js::trim(&o).to_string()).unwrap_or_default())
            } else {
                Err("No folder picker (zenity or kdialog) on this computer. Type the folder instead.".into())
            }
        }
    }
}

/// POST /api/pick-folder { purpose? }: { folder } ("" when cancelled) or { error }. Only on this computer itself.
pub fn post_pick_folder(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Folders can only be picked on this computer itself.");
    }
    let purpose = c.body.as_ref().and_then(|v| v.get("purpose")).and_then(Value::as_str).filter(|p| matches!(*p, "save" | "home")).unwrap_or("project");
    match pick_folder(b, purpose) {
        Ok(f) => Reply::ok(json!({ "folder": f })),
        Err(e) => Reply::ok(json!({ "error": e })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::{Outside, WebReply};
    use std::sync::Mutex;

    #[test]
    fn the_look_is_lightsmiths_own_theme() {
        let l = look_for(&json!({}));
        assert_eq!(l["theme"], "system");
        assert_eq!(l["colors"]["bg"], "#111316");
        assert_eq!(l["cube"], "#e0a84e");
        assert_eq!((l["font"].as_str(), l["still"].as_bool()), (Some("system"), Some(false)));
        let l = look_for(&json!({ "theme": "sandbar", "motion": "off", "font": "serif" }));
        assert_eq!(l["colors"]["bg"], "#f6f6f4", "Bob's light themes read as Light");
        assert_eq!((l["font"].as_str(), l["still"].as_bool()), (Some("serif"), Some(true)));
        let l = look_for(&json!({ "theme": "my-sea", "font": "comic", "custom": [{ "id": "my-sea", "colors": { "bg": "#E8F4F8", "accent": "#005f73", "text": "red" } }] }));
        assert_eq!(l["colors"]["bg"], "#e8f4f8");
        assert_eq!(l["colors"]["text"], "#1c1d1f", "a colour left out (or not #rrggbb) comes from Light");
        assert_eq!(l["cube"], "#005f73");
        assert_eq!(l["font"], "system");
        assert_eq!(look_for(&json!({ "theme": "hc-light" }))["colors"]["accent"], "#6b4200");
    }

    struct Picker {
        said: Option<String>,
        asked: Mutex<Vec<(String, Vec<String>)>>,
    }
    impl Outside for Picker {
        fn run(&self, file: &str, args: &[String], _t: Duration) -> Option<String> {
            self.asked.lock().unwrap().push((file.into(), args.to_vec()));
            self.said.clone()
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
            Err("no network in tests".into())
        }
    }

    fn zenity_here(p: &std::path::Path) -> bool {
        p.ends_with("zenity")
    }

    fn brain(platform: &str, said: Option<&str>, exists: fn(&std::path::Path) -> bool) -> (Brain, std::sync::Arc<Picker>) {
        let cfg = json!({});
        let mut m = crate::Machine::test();
        m.platform = platform.into();
        m.env.insert("PATH".into(), "/usr/bin".into());
        m.outside_exists = exists;
        let mut b = Brain::with_machine(crate::Home::new("/none/config.json".into(), None, &cfg), m);
        let p = std::sync::Arc::new(Picker { said: said.map(String::from), asked: Mutex::new(Vec::new()) });
        b.outside = p.clone();
        (b, p)
    }

    #[test]
    fn the_folder_picker_is_the_computers_own() {
        let (b, p) = brain("linux", Some("/home/x/Writing\n"), zenity_here);
        let r = post_pick_folder(&b, &Call::post("/api/pick-folder", json!({ "purpose": "save" })));
        assert_eq!(r.body, json!({ "folder": "/home/x/Writing" }));
        let asked = p.asked.lock().unwrap().clone();
        assert_eq!(asked[0].0, "zenity");
        assert!(asked[0].1.contains(&"Pick the folder to save pictures, clips, songs and sounds in".to_string()));
        let (b, _) = brain("linux", None, |_| false);
        let r = post_pick_folder(&b, &Call::post("/api/pick-folder", json!({})));
        assert_eq!(r.body["error"], "No folder picker (zenity or kdialog) on this computer. Type the folder instead.");
        let (b, _) = brain("darwin", None, |_| false);
        assert_eq!(post_pick_folder(&b, &Call::post("/api/pick-folder", json!({}))).body, json!({ "folder": "" }), "Cancel on a Mac");
        let (b, p) = brain("win32", Some("C:\\Work\r\n"), |_| false);
        assert_eq!(post_pick_folder(&b, &Call::post("/api/pick-folder", json!({ "purpose": "nope" }))).body, json!({ "folder": "C:\\Work" }));
        assert!(p.asked.lock().unwrap()[0].1.last().unwrap().contains("$d.Description = 'Pick a project folder'"));
        let mut far = Call::post("/api/pick-folder", json!({}));
        far.local = false;
        assert_eq!(post_pick_folder(&b, &far).status, 403);
    }
}
