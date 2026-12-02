// The plugin host's first piece (off unless BOB_CORE_PLUGINS=1): reading and checking plugin manifests. Nothing is
// installed, loaded or run here yet. A plugin is a folder <home>/plugins/<id>/ holding plugin.json:
//
//   {
//     "id": "games",                 lower-case letters, digits and '-', 2-32 long, starting with a letter; the
//                                    folder's own name; never one of Bob's core pieces (RESERVED)
//     "name": "Games",               what Settings shows, 1-60 characters, no control characters
//     "version": "1.0.0",            three whole numbers
//     "entry": "main.js",            the file that would be started, inside the plugin's folder
//     "permissions": ["brain"],      what it may touch, from PERMISSIONS; none is fine, unknown or twice is not
//     "pages": ["games.html"],       pages it adds, inside its folder (may be empty)
//     "description": "..."           optional, up to 300 characters
//   }
//
// Any other key is refused, so a typo ("permission") can't quietly hand out less, or more, than it says.
// Paths are checked as text: relative, '/'-separated, no '..', no drive or stream (':'), no backslashes and no
// Windows device names, so the same manifest means the same files on Windows, Mac, Linux and Android.
// Reading is done only when /api/core/plugins is asked, never at start or per request, so plugins cost chat nothing.

use serde_json::{json, Map, Value};
use std::path::Path;

/// What a plugin may ask for. Kept short on purpose; each new one is an owner decision.
pub const PERMISSIONS: &[&str] = &[
    "files",   // its own folder under Bob's home (reading and writing)
    "network", // the internet, through Bob's own route (Private web's rules apply)
    "brain",   // asking Bob's brain (chat, tools) through the local API
];

/// Ids a plugin can never take: Bob himself, this front door, and the pieces that stay core (owner: Lab, Forge and
/// Personality are not plugins).
pub const RESERVED: &[&str] = &["bob", "core", "brain", "settings", "plugins", "lab", "forge", "personality"];

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const KEYS: &[&str] = &["id", "name", "version", "entry", "permissions", "pages", "description"];

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub entry: String,
    pub permissions: Vec<String>,
    pub pages: Vec<String>,
    pub description: String,
}

impl Manifest {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "version": self.version, "entry": self.entry,
            "permissions": self.permissions, "pages": self.pages, "description": self.description,
            "installed": false, "running": false
        })
    }
}

pub fn valid_id(id: &str) -> Result<(), String> {
    let b = id.as_bytes();
    if b.len() < 2 || b.len() > 32 {
        return Err(format!("id \"{}\" must be 2 to 32 characters", clip(id)));
    }
    if !b[0].is_ascii_lowercase() {
        return Err(format!("id \"{}\" must start with a lower-case letter", clip(id)));
    }
    if !b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') || id.ends_with('-') || id.contains("--") {
        return Err(format!("id \"{}\" may hold only a-z, 0-9 and single '-' between them", clip(id)));
    }
    if RESERVED.contains(&id) {
        return Err(format!("id \"{id}\" belongs to Bob himself"));
    }
    Ok(())
}

/// A path inside the plugin's own folder, written the same on every system.
pub fn valid_inner_path(what: &str, p: &str) -> Result<(), String> {
    let bad = |why: &str| Err(format!("{what} \"{}\" {why}", clip(p)));
    if p.is_empty() || p.len() > 200 {
        return bad("must be 1 to 200 characters");
    }
    if p.chars().any(|c| c.is_control()) {
        return bad("holds a control character");
    }
    if p.starts_with('/') || p.contains('\\') || p.contains(':') {
        return bad("must be a relative path inside the plugin's folder, with '/' between folders");
    }
    for part in p.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return bad("must stay inside the plugin's folder (no '..', '.' or empty parts)");
        }
        if part.ends_with('.') || part.ends_with(' ') || part.contains(['<', '>', '"', '|', '?', '*']) {
            return bad("has a name Windows can't hold");
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
        if device {
            return bad("uses a Windows device name");
        }
    }
    Ok(())
}

fn valid_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3 && parts.iter().all(|n| !n.is_empty() && n.len() <= 9 && n.bytes().all(|c| c.is_ascii_digit()))
}

fn clip(s: &str) -> String {
    s.chars().take(40).collect()
}

fn text(m: &Map<String, Value>, key: &str) -> Result<String, String> {
    match m.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("\"{key}\" must be text")),
        None => Err(format!("\"{key}\" is missing")),
    }
}

fn list(m: &Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    match m.get(key) {
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("\"{key}\" must be a list of text")))
            .collect(),
        Some(_) => Err(format!("\"{key}\" must be a list")),
        None => Err(format!("\"{key}\" is missing")),
    }
}

/// Checks one manifest's text. `folder` is the name of the folder it was found in (the id must match it).
pub fn parse_manifest(raw: &str, folder: &str) -> Result<Manifest, String> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw); // a byte-order mark from Windows Notepad
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("plugin.json isn't valid JSON ({e})"))?;
    let m = v.as_object().ok_or("plugin.json must be one JSON object")?;
    if let Some(k) = m.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!("unknown key \"{}\" (known: {})", clip(k), KEYS.join(", ")));
    }
    let id = text(m, "id")?;
    valid_id(&id)?;
    if id != folder {
        return Err(format!("id \"{id}\" must match its folder's name \"{}\"", clip(folder)));
    }
    let name = text(m, "name")?;
    let n = name.trim().chars().count();
    if n == 0 || n > 60 || name.chars().any(|c| c.is_control()) {
        return Err("name must be 1 to 60 characters, with no control characters".into());
    }
    let version = text(m, "version")?;
    if !valid_version(&version) {
        return Err(format!("version \"{}\" must be three whole numbers, like 1.0.0", clip(&version)));
    }
    let entry = text(m, "entry")?;
    valid_inner_path("entry", &entry)?;
    let permissions = list(m, "permissions")?;
    for (i, p) in permissions.iter().enumerate() {
        if !PERMISSIONS.contains(&p.as_str()) {
            return Err(format!("unknown permission \"{}\" (known: {})", clip(p), PERMISSIONS.join(", ")));
        }
        if permissions[..i].contains(p) {
            return Err(format!("permission \"{p}\" is listed twice"));
        }
    }
    let pages = list(m, "pages")?;
    if pages.len() > 20 {
        return Err("at most 20 pages".into());
    }
    for p in &pages {
        valid_inner_path("page", p)?;
    }
    let description = match m.get("description") {
        None => String::new(),
        Some(Value::String(s)) if s.chars().count() <= 300 => s.clone(),
        Some(_) => return Err("description must be text of at most 300 characters".into()),
    };
    Ok(Manifest { id, name, version, entry, permissions, pages, description })
}

/// One folder's result: its manifest, or why it can't be used.
#[derive(Debug)]
pub struct Found {
    pub folder: String,
    pub manifest: Result<Manifest, String>,
}

/// Reads <plugins_dir>/*/plugin.json. Folders starting with '.' are skipped; a missing plugins folder is no plugins.
/// Folders that are links are refused: a plugin's files must really be inside Bob's home.
pub fn scan(plugins_dir: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(plugins_dir) else { return out };
    for e in rd.flatten() {
        let folder = e.file_name().to_string_lossy().into_owned();
        if folder.starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            out.push(Found { folder, manifest: Err("the plugin's folder is a link; it must really be in Bob's plugins folder".into()) });
            continue;
        }
        if !ft.is_dir() {
            continue;
        }
        let file = e.path().join("plugin.json");
        let manifest = match std::fs::symlink_metadata(&file) {
            Err(_) => Err("no plugin.json in this folder".into()),
            Ok(md) if !md.is_file() => Err("plugin.json must be a plain file".into()),
            Ok(md) if md.len() > MAX_MANIFEST_BYTES => Err("plugin.json is bigger than 64 KB".into()),
            Ok(_) => match std::fs::read_to_string(&file) {
                Err(e) => Err(format!("plugin.json can't be read ({e})")),
                Ok(raw) => parse_manifest(&raw, &folder),
            },
        };
        out.push(Found { folder, manifest });
    }
    out.sort_by(|a, b| a.folder.cmp(&b.folder));
    out
}

/// The answer to GET /api/core/plugins.
pub fn listing(home: Option<&Path>) -> Value {
    let Some(home) = home else {
        return json!({ "plugins": [], "problems": [{ "folder": "", "error": "Bob's home folder isn't known (BOB_AGENT_DIR or --home)" }] });
    };
    let found = scan(&home.join("plugins"));
    let plugins: Vec<Value> = found.iter().filter_map(|f| f.manifest.as_ref().ok().map(Manifest::to_json)).collect();
    let problems: Vec<Value> = found
        .iter()
        .filter_map(|f| f.manifest.as_ref().err().map(|e| json!({ "folder": f.folder, "error": e })))
        .collect();
    json!({ "plugins": plugins, "problems": problems })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Value {
        json!({ "id": "games", "name": "Games", "version": "1.0.0", "entry": "main.js",
                "permissions": ["brain"], "pages": ["pages/games.html"] })
    }
    fn check(v: &Value) -> Result<Manifest, String> {
        parse_manifest(&v.to_string(), v["id"].as_str().unwrap_or("games"))
    }
    fn with(key: &str, val: Value) -> Value {
        let mut v = good();
        v[key] = val;
        v
    }

    #[test]
    fn a_good_manifest_is_read() {
        let m = check(&good()).unwrap();
        assert_eq!(m.id, "games");
        assert_eq!(m.permissions, vec!["brain"]);
        assert_eq!(m.pages, vec!["pages/games.html"]);
        assert_eq!(m.description, "");
        // all three permissions, no pages, a description and a byte-order mark
        let v = json!({ "id": "star-citizen", "name": "Star Citizen co-pilot", "version": "0.10.2", "entry": "bin/copilot.exe",
                        "permissions": ["files", "network", "brain"], "pages": [], "description": "Helps in the cockpit." });
        assert!(parse_manifest(&format!("\u{feff}{v}"), "star-citizen").is_ok());
    }

    #[test]
    fn bad_ids_are_refused() {
        for id in ["", "g", "Games", "1games", "-games", "games-", "ga--mes", "ga_mes", "ga mes", "gämes", "../games",
                   "games/x", "lab", "forge", "personality", "core", "bob", &"a".repeat(33)] {
            assert!(check(&with("id", json!(id))).is_err(), "id {id:?} should be refused");
        }
        assert!(check(&with("id", json!(7))).is_err());
        assert!(valid_id("journey").is_ok() && valid_id("adventure-2").is_ok());
    }

    #[test]
    fn the_id_must_match_its_folder() {
        assert!(parse_manifest(&good().to_string(), "adventure").unwrap_err().contains("folder"));
    }

    #[test]
    fn unknown_or_doubled_permissions_are_refused() {
        for p in [json!(["brain", "camera"]), json!(["Files"]), json!(["files", "files"]), json!(["*"]), json!([""]), json!([1]), json!("brain")] {
            assert!(check(&with("permissions", p.clone())).is_err(), "{p} should be refused");
        }
        assert!(check(&with("permissions", json!(["brain", "camera"]))).unwrap_err().contains("unknown permission \"camera\""));
        assert!(check(&with("permissions", json!([]))).is_ok());
    }

    #[test]
    fn paths_must_stay_inside_the_plugin() {
        for p in ["../evil.js", "a/../../evil.js", "..", "./main.js", "/etc/passwd", "\\evil.js", "a\\..\\b.js", "C:/x.js", "c:evil.js",
                  "main.js:stream", "a//b.js", "a/", "", "main.js.", "con.js", "lib/NUL", "com1.txt", "a?.js", "a\u{0}b", &"x".repeat(201)] {
            assert!(check(&with("entry", json!(p))).is_err(), "entry {p:?} should be refused");
            assert!(check(&with("pages", json!(["ok.html", p]))).is_err(), "page {p:?} should be refused");
        }
        for p in ["main.js", "bin/copilot.exe", ".hidden/x.js", "a..b.js", "console.js", "com10.txt"] {
            assert!(check(&with("entry", json!(p))).is_ok(), "entry {p:?} should be fine");
        }
    }

    #[test]
    fn missing_wrong_and_unknown_keys_are_refused() {
        for k in ["id", "name", "version", "entry", "permissions", "pages"] {
            let mut v = good();
            v.as_object_mut().unwrap().remove(k);
            assert!(check(&v).unwrap_err().contains("missing"), "{k}");
        }
        assert!(check(&with("permission", json!(["files"]))).unwrap_err().contains("unknown key"));
        for (k, v) in [("version", json!("1.0")), ("version", json!("1.0.0-beta")), ("version", json!("v1.0.0")), ("name", json!("")),
                       ("name", json!("  ")), ("name", json!("a\nb")), ("name", json!("x".repeat(61))), ("description", json!(5)),
                       ("description", json!("x".repeat(301))), ("pages", json!(vec!["a.html"; 21]))] {
            assert!(check(&with(k, v.clone())).is_err(), "{k}={v} should be refused");
        }
        assert!(parse_manifest("not json", "games").is_err());
        assert!(parse_manifest("[1,2]", "games").is_err());
    }

    // A fake plugins folder in the test's own temporary space (never Bob's real home).
    #[test]
    fn a_plugins_folder_is_listed_with_its_problems() {
        let dir = std::env::temp_dir().join(format!("bob-core-plugins-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plugins = dir.join("plugins");
        for f in ["games", "journey", "Bad", ".hidden", "empty"] {
            std::fs::create_dir_all(plugins.join(f)).unwrap();
        }
        std::fs::write(plugins.join("games/plugin.json"), good().to_string()).unwrap();
        std::fs::write(plugins.join("journey/plugin.json"), with("id", json!("journey")).to_string().replace("main.js", "../main.js")).unwrap();
        std::fs::write(plugins.join("Bad/plugin.json"), with("id", json!("Bad")).to_string()).unwrap();
        std::fs::write(plugins.join("loose-file.json"), "{}").unwrap();
        let v = listing(Some(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(v["plugins"].as_array().unwrap().len(), 1, "{v}");
        assert_eq!(v["plugins"][0]["id"], "games");
        assert_eq!(v["plugins"][0]["installed"], false);
        let probs: Vec<&str> = v["problems"].as_array().unwrap().iter().map(|p| p["folder"].as_str().unwrap()).collect();
        assert_eq!(probs, vec!["Bad", "empty", "journey"], "{v}");
        assert!(listing(Some(&dir.join("nowhere")))["plugins"].as_array().unwrap().is_empty());
        assert!(!listing(None)["problems"].as_array().unwrap().is_empty());
    }
}
