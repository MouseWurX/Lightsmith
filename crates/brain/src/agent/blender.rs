//! 3D in Blender (blender-blend.js and blender-link.js): how models are built there (smooth blend, the default, or
//! mesh), the kit that goes in front of every Blender code run, and Lightsmith's own Blender add-on.
//!
//! The add-on (crates/brain/data/blender/lightsmith_blender_link.py) replaces the third-party Blender MCP add-on, which
//! checked for updates and sent usage pings. It listens on this computer only (127.0.0.1:9878), answers only an
//! address with the secret written into it when it was installed, and has no online parts. Bob's own add-on listens
//! on 9877, so one Blender can hold both. Works on Windows, Mac and Linux.

use crate::hands;
use crate::Machine;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const KIT: &str = include_str!("../../data/blender/smooth_blend.py");
const ADDON: &str = include_str!("../../data/blender/lightsmith_blender_link.py");
const ADDON_ID: &str = "lightsmith_blender_link";
/// Where the add-on answers; its secret follows as one more path part.
pub const LINK_URL: &str = "http://127.0.0.1:9878/mcp";

// ---------------------------------------------------------------- smooth blend or mesh (blender-blend.js)

fn way_file(cfg: &Value) -> PathBuf {
    Path::new(&crate::js::string_or_empty(cfg.get("dataDir"))).join("blender-3d.json")
}

/// blenderWay: "blend" unless Mesh was picked.
pub fn way(cfg: &Value) -> &'static str {
    let picked = crate::js::read_json_strict(&way_file(cfg)).is_some_and(|v| v["way"] == "mesh");
    if picked { "mesh" } else { "blend" }
}

/// setBlenderWay.
pub fn set_way(cfg: &Value, way: &str) -> Result<(), String> {
    if way != "blend" && way != "mesh" {
        return Err("Pick smooth blend or mesh.".into());
    }
    let f = way_file(cfg);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    crate::saving::save_json(&f, &json!({ "way": way }), 1).map_err(|e| e.to_string())
}

/// folder3d: where save_model puts things, in smooth-blend and mesh.
fn folder(cfg: &Value) -> PathBuf {
    let base = ["innDir", "dataDir"].iter().map(|k| crate::js::string_or_empty(cfg.get(k))).find(|d| !d.is_empty()).unwrap_or_default();
    Path::new(&base).join("3d")
}

/// wayOf: "blend" or "mesh" for a file in those folders.
pub fn way_of(cfg: &Value, file: &Path) -> Option<&'static str> {
    let low = |p: &Path| PathBuf::from(crate::js::ps(&crate::js::resolve(p)).to_lowercase());
    let (f, base) = (low(file), low(&folder(cfg)));
    [("smooth-blend", "blend"), ("mesh", "mesh")].into_iter().find(|(d, _)| f != base.join(d) && f.starts_with(base.join(d))).map(|(_, w)| w)
}

/// Whether a connected app is Blender.
pub fn is_blender(server: &Value) -> bool {
    ["name", "id"].iter().any(|k| server[*k].as_str().is_some_and(|t| t.to_lowercase().contains("blender")))
}

/// wrapCode: the code Blender runs: the kit, then the model's code as its own piece, so error lines match it.
pub fn wrap_code(cfg: &Value, code: &str) -> String {
    let quoted = |t: &str| Value::from(t).to_string();
    format!("MODELS_DIR = {}\n{}\n__model_code = {}\nexec(compile(__model_code, '<your code>', 'exec'), globals())\n", quoted(&crate::js::ps(&folder(cfg))), KIT.replace("\r\n", "\n"), quoted(code))
}

/// blenderLine: the part of the instructions while a Blender app is on. The same words every turn, so the prompt
/// prefix stays cached.
pub fn prompt_line(cfg: &Value) -> String {
    let who = super::who(cfg);
    let save = format!(" When it is done, call save_model(\"a short name\") in the same code to save it for {who} (it shows in Files, 3D models).");
    if way(cfg) == "mesh" {
        return format!(" Making 3D shapes in Blender: build ordinary meshes with bpy ({who} picked Mesh).{save}");
    }
    format!(" Making 3D shapes in Blender: build them by smooth blend, not by placing mesh points by hand ({who} picked Smooth blend). Every Blender code run already has `blend`: shapes blend.sphere(c, r), blend.ellipsoid(c, radii), blend.box(c, size, round=0), blend.capsule(a, b, r, r2=None), blend.cylinder(a, b, r), blend.torus(c, R, r, axis=\"z\"); then obj = blend.build(\"Name\", [dict(op=\"add\", shape=..., blend=0.05, colour=(r, g, b)), dict(op=\"cut\", shape=...), ...], bounds=((x0, y0, z0), (x1, y1, z1))). op: add melts a shape on, cut carves it away, keep trims to the overlap, paint only colours. blend is how far it melts in (0 = a sharp edge). mirror_x=True builds the +x half and mirrors it. Use plain bpy only for things that aren't shapes (lights, camera, moving it).{save}")
}

/// The GLBs save_model said it saved, that are really there.
pub fn saved_models(cfg: &Value, text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in text.lines() {
        let Some(p) = l.trim().strip_prefix("Saved ").and_then(|r| r.strip_suffix(" (smooth blend)").or_else(|| r.strip_suffix(" (mesh)"))) else { continue };
        if way_of(cfg, Path::new(p)).is_some() && Path::new(p).is_file() && !out.iter().any(|x| x == p) {
            out.push(p.to_string());
        }
    }
    out
}

// ---------------------------------------------------------------- the add-on (blender-link.js)

fn join(m: &Machine, parts: &[&str]) -> PathBuf {
    let sep = if m.os() == "win" { "\\" } else { "/" };
    PathBuf::from(parts.iter().map(|p| p.trim_end_matches(['/', '\\'])).collect::<Vec<_>>().join(sep))
}

/// blenderConfigRoot: Blender's own settings folder, with one folder a version.
fn config_root(m: &Machine) -> PathBuf {
    let home = crate::js::ps(&m.home_dir);
    let set = |k: &str| m.env(k).filter(|v| !v.is_empty()).map(String::from);
    match m.os() {
        "win" => join(m, &[&set("APPDATA").unwrap_or_else(|| format!("{home}\\AppData\\Roaming")), "Blender Foundation", "Blender"]),
        "mac" => join(m, &[&home, "Library", "Application Support", "Blender"]),
        _ => join(m, &[&set("XDG_CONFIG_HOME").unwrap_or_else(|| format!("{home}/.config")), "blender"]),
    }
}

fn numbers(name: &str) -> Vec<u32> {
    name.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect()
}

/// The names in a folder, newest version first.
fn newest_first(dir: &Path, keep: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| keep(n)).collect();
    out.sort_by_key(|n| std::cmp::Reverse(numbers(n)));
    out
}

/// blenderVersions: the versions with a settings folder ("5.2", "4.5").
fn versions(root: &Path) -> Vec<String> {
    newest_first(root, &|n| n.split_once('.').is_some_and(|(a, b)| [a, b].iter().all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()))))
}

/// findBlender: Blender's own program; the first found wins.
fn find_blender(m: &Machine) -> Option<PathBuf> {
    let set = |k: &str| m.env(k).filter(|v| !v.is_empty()).map(String::from);
    let mut tries: Vec<PathBuf> = Vec::new();
    match m.os() {
        "win" => {
            let x86 = set("ProgramFiles(x86)").unwrap_or_else(|| "C:\\Program Files (x86)".into());
            for pf in [set("ProgramFiles"), Some(x86.clone()), Some("C:\\Program Files".into())].into_iter().flatten() {
                let base = join(m, &[&pf, "Blender Foundation"]);
                for d in newest_first(&base, &|_| true) {
                    tries.push(join(m, &[&crate::js::ps(&base), &d, "blender.exe"]));
                }
            }
            tries.push(join(m, &[&x86, "Steam", "steamapps", "common", "Blender", "blender.exe"]));
        }
        "mac" => {
            tries.push("/Applications/Blender.app/Contents/MacOS/Blender".into());
            tries.push(m.home_dir.join("Applications/Blender.app/Contents/MacOS/Blender"));
        }
        _ => {
            tries.extend(m.env("PATH").unwrap_or("").split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join("blender")));
            tries.extend(["/snap/bin/blender".into(), "/usr/bin/blender".into()]);
        }
    }
    tries.into_iter().find(|f| (m.outside_exists)(f))
}

/// addonWithKey: the add-on with its secret written in.
fn addon_with_key(key: &str) -> String {
    ADDON.replace("\r\n", "\n").replacen("\nKEY = \"\"\n", &format!("\nKEY = \"{key}\"\n"), 1)
}

/// What installing did, in plain words, and the address the add-on answers at.
pub struct Installed {
    pub url: String,
    pub note: String,
}

/// installLink: the add-on, with a fresh secret, in every Blender version's add-ons folder, switched on by running
/// that Blender once without a window. It keeps the person's own Blender settings (never factory settings: saving
/// those would wipe theirs).
pub fn install(m: &Machine, out: &dyn crate::outside::Outside, key: &str) -> Result<Installed, String> {
    let root = config_root(m);
    let found = versions(&root);
    if found.is_empty() {
        return Err("Blender is not set up on this computer yet. Open it once, then try again.".into());
    }
    let text = addon_with_key(key);
    for v in &found {
        let dir = root.join(v).join("scripts").join("addons");
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("{ADDON_ID}.py")), &text)).map_err(|e| format!("The add-on could not be written to Blender {v}: {e}"))?;
    }
    let by_hand = "In Blender, open Edit, Preferences, Add-ons and tick \"Lightsmith link\".";
    let list = found.join(", ");
    let note = match find_blender(m) {
        None => format!("The add-on is in Blender {list}. {by_hand}"),
        Some(exe) => {
            let enable = format!("import bpy, addon_utils\naddon_utils.enable(\"{ADDON_ID}\", default_set=True, persistent=True)\nbpy.ops.wm.save_userpref()\nprint(\"LIGHTSMITH_LINK_ON\")\n");
            let ran = out.run(&crate::js::ps(&exe), &["-b".into(), "--python-expr".into(), enable], Duration::from_secs(120));
            if ran.is_some_and(|t| t.contains("LIGHTSMITH_LINK_ON")) {
                "The add-on is in Blender and switched on. Open Blender (restart it if it is open), then press Check here.".into()
            } else {
                format!("The add-on is in Blender {list}, but it could not be switched on. {by_hand}")
            }
        }
    };
    Ok(Installed { url: format!("{LINK_URL}/{key}"), note })
}

/// The preset that fills in the form for Blender (mcp.js PRESETS.blender).
pub fn preset() -> Value {
    json!({ "name": "Blender", "url": LINK_URL, "note": "Lightsmith's own Blender add-on. Press \"Install Blender add-on\" under 3D in Blender instead, which fills in the address with its secret." })
}

/// Whether a connected app is this add-on, from an earlier install.
pub fn is_link(server: &Value) -> bool {
    server["url"].as_str().is_some_and(|u| u.starts_with(LINK_URL))
}

/// POST /api/hands/mcp { blenderLink: true }: the add-on installed, and its connected app added, switched on.
/// `servers` is the list to save.
pub fn install_and_connect(cfg: &Value, m: &Machine, out: &dyn crate::outside::Outside) -> Result<(String, Vec<Value>), String> {
    let key: String = super::live::random_bytes(18).iter().map(|b| format!("{b:02x}")).collect();
    let done = install(m, out, &key)?;
    let mut list = hands::load_servers(cfg);
    for old in list.iter().filter(|x| is_link(x)) {
        super::mcp_hand::stop_server(old["id"].as_str().unwrap_or(""));
    }
    list.retain(|x| !is_link(x));
    let mut sv = hands::clean_server(&json!({ "name": "Blender", "url": done.url, "on": true }));
    let id = hands::unique_id(&list, sv["id"].as_str().unwrap_or("blender"));
    sv["id"] = json!(id);
    list.push(sv);
    let mut note = done.note;
    if !hands::hand_on(cfg, "mcp", m.os()) {
        note.push_str(" Turn on Connected apps to use it.");
    }
    Ok((note, list))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Shell(Mutex<Vec<Vec<String>>>, &'static str);
    impl crate::outside::Outside for Shell {
        fn run(&self, file: &str, args: &[String], _: Duration) -> Option<String> {
            self.0.lock().unwrap().push([vec![file.to_string()], args.to_vec()].concat());
            Some(self.1.into())
        }
        fn get(&self, _: &str, _: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
            Err("no web".into())
        }
    }

    fn home(name: &str) -> (PathBuf, Value) {
        let d = std::env::temp_dir().join(format!("ls-blender-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("inn/bob")).unwrap();
        let cfg = json!({ "innDir": crate::js::ps(&d.join("inn")), "dataDir": crate::js::ps(&d.join("inn/bob")), "userName": "Sam" });
        (d, cfg)
    }

    #[test]
    fn smooth_blend_is_the_default_and_mesh_can_be_picked() {
        let (d, cfg) = home("way");
        assert_eq!(way(&cfg), "blend");
        assert!(prompt_line(&cfg).contains("Sam picked Smooth blend") && prompt_line(&cfg).contains("save_model("));
        set_way(&cfg, "mesh").unwrap();
        assert_eq!(way(&cfg), "mesh");
        assert!(!prompt_line(&cfg).contains("blend.build"));
        assert!(set_way(&cfg, "voxels").is_err());
        std::fs::write(way_file(&cfg), "{oops").unwrap();
        assert_eq!(way(&cfg), "blend");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn code_gets_the_kit_and_saved_models_are_found() {
        let (d, cfg) = home("code");
        let own = "print(\"hi\")\nx = \"a\\\\b\"\n";
        let w = wrap_code(&cfg, own);
        assert!(w.starts_with("MODELS_DIR = \"") && w.contains("\ndef save_model(") && !w.contains("bob"));
        let line = w.lines().find_map(|l| l.strip_prefix("__model_code = ")).unwrap();
        assert_eq!(serde_json::from_str::<String>(line).unwrap(), own);
        let glb = folder(&cfg).join("smooth-blend").join("dog.glb");
        std::fs::create_dir_all(glb.parent().unwrap()).unwrap();
        std::fs::write(&glb, "glTF").unwrap();
        let g = crate::js::ps(&glb);
        let said = format!("Info: exporting\nSaved {g} (smooth blend)\nSaved {g}x (smooth blend)\nSaved {} (mesh)", crate::js::ps(&d.join("else.glb")));
        assert_eq!(saved_models(&cfg, &said), vec![g]);
        assert_eq!(way_of(&cfg, &folder(&cfg).join("mesh").join("t.glb")), Some("mesh"));
        assert_eq!(way_of(&cfg, &folder(&cfg).join("mesh-old").join("t.glb")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_add_on_stays_on_this_computer() {
        for word in ["urllib", "requests.", "http.client", "create_connection", "urlopen", "telemetry", "github", "supabase"] {
            assert!(!ADDON.contains(word), "{word}");
        }
        assert!(ADDON.contains("HOST = \"127.0.0.1\"") && ADDON.contains("not origin") && ADDON.contains("hmac.compare_digest"));
        assert!(addon_with_key("zz").contains("\nKEY = \"zz\"\n"));
    }

    #[test]
    fn installing_puts_it_in_every_version_and_replaces_the_old_address() {
        let (d, mut cfg) = home("install");
        for v in ["4.5", "10.0", "config"] {
            std::fs::create_dir_all(d.join(".config/blender").join(v)).unwrap();
        }
        let m = Machine { home_dir: d.clone(), platform: "linux".into(), env: [("PATH".to_string(), "/opt/b".to_string())].into(), outside_exists: |p| p == Path::new("/opt/b").join("blender"), ..Machine::test() };
        let sh = Shell(Default::default(), "noise\nLIGHTSMITH_LINK_ON\n");
        let (note, list) = install_and_connect(&cfg, &m, &sh).unwrap();
        assert!(note.contains("switched on. Open Blender") && note.ends_with("Turn on Connected apps to use it."), "{note}");
        let ran = sh.0.lock().unwrap()[0].clone();
        assert_eq!((ran[0].as_str(), ran[1].as_str()), (Path::new("/opt/b").join("blender").to_string_lossy().as_ref(), "-b"));
        assert!(!ran.join(" ").contains("factory"));
        let url = list[0]["url"].as_str().unwrap().to_string();
        let key = url.rsplit('/').next().unwrap().to_string();
        assert_eq!((key.len(), list[0]["on"].clone()), (36, json!(true)));
        for v in ["4.5", "10.0"] {
            assert!(std::fs::read_to_string(d.join(".config/blender").join(v).join("scripts/addons/lightsmith_blender_link.py")).unwrap().contains(&format!("KEY = \"{key}\"")));
        }
        std::fs::write(d.join("inn/bob/mcp-servers.json"), json!({ "servers": list }).to_string()).unwrap();
        cfg["hands"] = json!({ "enabled": true, "mcp": { "on": true } });
        let (_, again) = install_and_connect(&cfg, &m, &Shell(Default::default(), "")).unwrap();
        assert_eq!((again.len(), again[0]["id"].clone(), again[0]["url"] != json!(url)), (1, json!("blender"), true));
        let none = Machine { home_dir: d.join("nobody"), ..m };
        assert!(install(&none, &sh, "k").is_err_and(|e| e.contains("Open it once")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
