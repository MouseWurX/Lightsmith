// Where your home folder is (your models, engines, notes and settings), found at start-up the way Bob's window
// program found it before his brain loaded (Bob's app/light/start-core.mjs findHome, electron/home-json.cjs and
// electron/home-setup.cjs homeFileFor, src/platform.js defaultHome, src/home.js suggestedHome and homeProblem).
// bob-core runs this when the window starts it on its own (crates/core/src/starter.rs), so no Node program is needed.
// Lightsmith keeps its own home and its own pointer (appData/Lightsmith/home.json) and its own port (7787), so it can
// sit beside Bob on one computer without touching him (owner, 23 Dec 2026). Bob's pointer and settings are only ever
// read, to find the models he already has.
//
// Pure: the computer comes in as a `Machine` and the disk as a `Disk`, so tests never read the real one.

use crate::config::Machine;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// What the finder may ask of the disk.
pub struct Disk<'a> {
    pub exists: &'a dyn Fn(&Path) -> bool,
    pub is_dir: &'a dyn Fn(&Path) -> bool,
    /// A file's text, or why it can't be read.
    pub read: &'a dyn Fn(&Path) -> Result<String, String>,
    /// Whether a new file may be saved in this folder.
    pub writable: &'a dyn Fn(&Path) -> bool,
    /// The names in a folder, or None when it can't be read.
    pub list: &'a dyn Fn(&Path) -> Option<Vec<String>>,
}

impl Disk<'static> {
    /// The real disk, for the running program only.
    pub fn real() -> Disk<'static> {
        Disk {
            exists: &|p| p.exists(),
            is_dir: &|p| p.is_dir(),
            read: &|p| std::fs::read_to_string(p).map_err(|e| e.to_string()),
            writable: &|d| {
                let t = d.join(format!(".lightsmith-write-test-{}", std::process::id()));
                let ok = std::fs::write(&t, b"").is_ok();
                let _ = std::fs::remove_file(&t);
                ok
            },
            list: &|d| std::fs::read_dir(d).ok().map(|r| r.filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned())).collect()),
        }
    }
}

/// What the finder found.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// The home is known: its folder, its config.json, where it came from, and home.json as read.
    Here { agent_dir: PathBuf, config: PathBuf, source: String, home: Map<String, Value> },
    /// A fresh computer: ask where to keep things (ask_text), then note the answer in home.json.
    Ask { home: Map<String, Value> },
    /// A move of the home is waiting (noted in `file` by Settings, "Home folder"): finish it first.
    Move { home: Map<String, Value>, file: PathBuf },
    /// home.json is there but can't be read: stop, never guess.
    Problem(String),
}

/// Lightsmith's own port, apart from Bob's 7777, so both can run on one computer.
pub const PORT: u16 = 7787;
/// Bob's port: Lightsmith never takes it.
pub const BOB_PORT: u16 = 7777;

/// Electron's appData: %APPDATA%, ~/Library/Application Support, or ~/.config.
pub fn app_data_dir(m: &Machine) -> PathBuf {
    let env = |k: &str| m.env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    match m.os() {
        "win" => env("APPDATA").unwrap_or_else(|| m.home_dir.join("AppData").join("Roaming")),
        "mac" => m.home_dir.join("Library").join("Application Support"),
        _ => env("XDG_CONFIG_HOME").unwrap_or_else(|| m.home_dir.join(".config")),
    }
}

/// Lightsmith's own pointer to its home folder. Bob's (appData/Bob/home.json) is never written.
pub fn own_pointer(m: &Machine) -> PathBuf {
    app_data_dir(m).join("Lightsmith").join("home.json")
}

/// Bob's pointer to his home folder: read only, to find his models.
pub fn bob_pointer(m: &Machine) -> PathBuf {
    app_data_dir(m).join("Bob").join("home.json")
}

/// Bob's home folder, when this computer has one: his pointer's folder, else his old default folder with an "inn"
/// folder in it. Read only; None when there is none or his pointer can't be read.
/// An earlier Lightsmith wrote its own home into Bob's pointer; a Bob pointer that names Lightsmith's home is
/// that leftover, not Bob's.
pub fn bob_home(m: &Machine, disk: &Disk) -> Option<PathBuf> {
    let agent_in = |p: &Path| -> Option<String> {
        let t = (disk.read)(p).ok()?;
        let v: Value = serde_json::from_str(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()?;
        v.get("agentDir").and_then(Value::as_str).filter(|a| !a.is_empty()).map(str::to_string)
    };
    let p = bob_pointer(m);
    if (disk.exists)(&p) {
        let a = agent_in(&p)?;
        let mine = agent_in(&own_pointer(m));
        if mine.as_deref().map(str::to_lowercase) != Some(a.to_lowercase()) {
            return Some(PathBuf::from(a));
        }
    }
    let old = default_home(m);
    (disk.exists)(&old.join("inn")).then_some(old)
}

/// The folders where Bob keeps models (his models folder, his bobModelsDir, his modelSearchRoots), for Lightsmith to
/// look in as well. Only reads Bob's files.
pub fn bob_model_roots(m: &Machine, disk: &Disk) -> Vec<String> {
    let Some(home) = bob_home(m, disk) else { return vec![] };
    let mut roots = vec![home.join("models")];
    let config = [home.join("config.json"), home.join("bob").join("config.json")].into_iter().find(|f| (disk.exists)(f));
    if let Some(v) = config.and_then(|c| (disk.read)(&c).ok()).and_then(|t| serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()) {
        if let Some(d) = v.get("bobModelsDir").and_then(Value::as_str).filter(|d| !d.is_empty()) {
            roots.push(PathBuf::from(d));
        }
        for r in v.get("modelSearchRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            roots.push(PathBuf::from(r));
        }
    }
    let mut out: Vec<String> = vec![];
    for r in roots.into_iter().filter(|r| (disk.is_dir)(r)) {
        let t = r.to_string_lossy().into_owned();
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Whether `dir` is Bob's home folder (Lightsmith never uses it as its own).
pub fn is_bob_home(dir: &Path, m: &Machine, disk: &Disk) -> bool {
    let low = |p: &Path| crate::js::resolve(p).to_string_lossy().to_lowercase().trim_end_matches(['/', '\\']).to_string();
    bob_home(m, disk).is_some_and(|b| low(&b) == low(dir))
}

/// platform.js defaultHome: where an older Bob kept his things before the home could be chosen.
pub fn default_home(m: &Machine) -> PathBuf {
    let env = |k: &str| m.env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    match m.os() {
        "win" => env("LOCALAPPDATA").unwrap_or_else(|| m.home_dir.join("AppData").join("Local")).join("Bob"),
        "mac" => m.home_dir.join("Library").join("Application Support").join("Bob").join("home"),
        _ => env("XDG_DATA_HOME").unwrap_or_else(|| m.home_dir.join(".local").join("share")).join("bob"),
    }
}

/// home.js suggestedHome, for a computer with no home yet: a "Lightsmith" folder in your own folder, on every system.
/// Visible, never emptied by clean-up tools, and not synced (Desktop and Documents often are).
pub fn suggested_home(m: &Machine) -> PathBuf {
    m.home_dir.join("Lightsmith")
}

/// The first home.json that exists: (its settings, the file), or why it can't be read. None there: empty settings.
pub fn read_home_from(files: &[PathBuf], disk: &Disk) -> Result<(Map<String, Value>, Option<PathBuf>), String> {
    for f in files {
        if !(disk.exists)(f) {
            continue;
        }
        let why = match (disk.read)(f) {
            Ok(t) => match serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)) {
                Ok(Value::Object(home)) => return Ok((home, Some(f.clone()))),
                Ok(_) => "it isn't a { ... } list of settings".to_string(),
                Err(e) => e.to_string(),
            },
            Err(e) => e,
        };
        return Err(format!(
            "Lightsmith can't read {} ({why}), so it can't tell which home folder is yours. It won't guess, because it could open someone else's things.\n\nFix that file or delete it, then open Lightsmith again. Save it as plain UTF-8, for example with Notepad.",
            f.display()
        ));
    }
    Ok((Map::new(), None))
}

/// electron/main.cjs findNearbyHome: a folder at or up to four above the program with an "inn" folder in it (a
/// portable copy kept beside its home).
pub fn find_nearby_home(exe_dir: &Path, disk: &Disk) -> Map<String, Value> {
    let mut out = Map::new();
    let mut dir = exe_dir.to_path_buf();
    for _ in 0..5 {
        let inn = dir.join("inn");
        if (disk.exists)(&inn) && (disk.is_dir)(&inn) {
            out.insert("agentDir".into(), Value::String(dir.to_string_lossy().into_owned()));
            if let Some(c) = [dir.join("bob").join("config.json"), dir.join("config.json")].into_iter().find(|f| (disk.exists)(f)) {
                out.insert("config".into(), Value::String(c.to_string_lossy().into_owned()));
            }
            return out;
        }
        match dir.parent() {
            Some(up) if up != dir => dir = up.to_path_buf(),
            _ => break,
        }
    }
    out
}

fn text(home: &Map<String, Value>, k: &str) -> String {
    home.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// start-core.mjs findHome, for Lightsmith: home.json beside the program, then Lightsmith's own pointer; a home just
/// above the program; then BOB_AGENT_DIR; else ask. Bob's pointer and Bob's old default folder are not used: that is
/// Bob's home, and Lightsmith keeps its own.
pub fn find_home(exe_dir: &Path, m: &Machine, disk: &Disk) -> Found {
    let files = [exe_dir.join("home.json"), own_pointer(m)];
    let (mut home, file) = match read_home_from(&files, disk) {
        Ok(r) => r,
        Err(why) => return Found::Problem(why),
    };
    if text(&home, "agentDir").is_empty() {
        let mut near = find_nearby_home(exe_dir, disk);
        near.extend(home);
        home = near;
    }
    if !text(&home, "agentDir").is_empty() && !text(&home, "moveTo").is_empty() {
        return Found::Move { home, file: file.unwrap_or_default() };
    }
    let mut agent = text(&home, "agentDir");
    if agent.is_empty() {
        agent = m.env("BOB_AGENT_DIR").unwrap_or("").to_string();
    }
    if agent.is_empty() {
        // The first Lightsmith build wrote its home into Bob's pointer. When that pointer names the folder Lightsmith
        // suggests (your own folder's "Lightsmith", which Bob never suggests), it is Lightsmith's home: use it, and
        // the starter notes it in Lightsmith's own pointer. Bob's file is left as it is.
        let left = bob_pointer(m);
        if let Ok((bob, Some(_))) = read_home_from(std::slice::from_ref(&left), disk) {
            let a = text(&bob, "agentDir");
            let same = |x: &Path, y: &Path| crate::js::resolve(x).to_string_lossy().to_lowercase() == crate::js::resolve(y).to_string_lossy().to_lowercase();
            if !a.is_empty() && same(Path::new(&a), &suggested_home(m)) {
                agent = a;
            }
        }
    }
    if agent.is_empty() {
        return Found::Ask { home };
    }
    let agent_dir = PathBuf::from(&agent);
    let config = match text(&home, "config") {
        c if c.is_empty() => agent_dir.join("config.json"),
        c => PathBuf::from(c),
    };
    Found::Here { agent_dir, config, source: text(&home, "source"), home }
}

/// home-setup.cjs homeFileFor: which home.json to write when the home is chosen or moved. The one beside the program
/// if it is there, or if that folder can be written (a portable copy; never on a Mac, where the program sits inside
/// its bundle), else Lightsmith's own pointer in appData/Lightsmith (nothing else is kept there). Never Bob's.
pub fn home_file_for(exe_dir: &Path, m: &Machine, disk: &Disk) -> PathBuf {
    let here = exe_dir.join("home.json");
    if (disk.exists)(&here) || (m.os() != "mac" && (disk.writable)(exe_dir)) {
        return here;
    }
    own_pointer(m)
}

/// home.js homeProblem: why a folder can't be your home, or "" when it can. `current` is the home in use.
pub fn home_problem(dir: &str, current: &str, m: &Machine, disk: &Disk) -> String {
    let d = dir.trim();
    if d.is_empty() {
        return "Pick a folder.".into();
    }
    if d.contains('\0') || d.len() > 500 {
        return "That doesn't look like a folder.".into();
    }
    let drive = |s: &str| {
        let b = s.as_bytes();
        b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
    };
    if !Path::new(d).is_absolute() && !d.starts_with('/') && !(drive(d) && d.len() > 2 && matches!(d.as_bytes()[2], b'\\' | b'/')) {
        return "Give the whole path, like D:\\Lightsmith on Windows or /home/you/Lightsmith.".into();
    }
    let full = crate::js::resolve(Path::new(d));
    let whole_drive = full.parent().is_none() || (drive(d) && d.trim_end_matches(['\\', '/']).len() == 2);
    if whole_drive {
        return "Pick a folder, not a whole drive. A new folder on that drive is fine.".into();
    }
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    if !current.is_empty() && low(&full) == low(&crate::js::resolve(Path::new(current))) {
        return String::new();
    }
    if is_bob_home(&full, m, disk) {
        return "That is Bob's home folder. Lightsmith keeps its own so the two never get in each other's way, and it finds Bob's models by itself. Pick another folder.".into();
    }
    let t = crate::files::temp_like(m, &full.to_string_lossy());
    if !t.is_empty() {
        return format!(
            "That folder is inside {t}, which clean-up tools empty, so your models would be lost. Pick a folder of your own, like {}.",
            suggested_home(m).display()
        );
    }
    if !current.is_empty() {
        let cur = low(&crate::js::resolve(Path::new(current)));
        if low(&full).starts_with(&format!("{cur}{}", std::path::MAIN_SEPARATOR)) {
            return "That folder is inside your current home folder. Pick one outside it.".into();
        }
    }
    if (disk.exists)(&full) {
        if !(disk.is_dir)(&full) {
            return "That is a file, not a folder.".into();
        }
        let Some(names) = (disk.list)(&full) else { return format!("Lightsmith can't read {}.", full.display()) };
        if !names.is_empty() && !names.iter().any(|n| n == "inn") {
            return "That folder already has other things in it. Pick an empty folder, or a new folder inside it, so your models and settings stay apart from your other files.".into();
        }
    }
    // The nearest folder that exists must allow saving (the home folder is made on the way).
    let mut p = full.clone();
    while !(disk.exists)(&p) {
        match p.parent() {
            Some(up) if up != p => p = up.to_path_buf(),
            _ => break,
        }
    }
    if !(disk.writable)(&p) {
        return format!("Lightsmith can't save files in {}. Pick a folder you can save files in.", p.display());
    }
    String::new()
}

/// home.js synced: the cloud service a folder syncs with, or "".
pub fn synced(dir: &str) -> &'static str {
    crate::files::synced(dir)
}

/// The warning for a cloud-synced home folder.
pub fn cloud_warning(name: &str, m: &Machine) -> String {
    format!(
        "This is a {name} folder, synced to the cloud. Lightsmith recommends against it: every model (tens of GB) would be uploaded, and a sync pause or re-download can break a model while it is in use. A plain folder on this computer is better, like {}.",
        suggested_home(m).display()
    )
}

/// The first-run question (home-setup.cjs askForHome), in Lightsmith's words.
pub fn ask_text(suggested: &Path) -> (String, String, String) {
    (
        "Choose a home folder".into(),
        "Where should Lightsmith keep your models and settings?".into(),
        format!(
            "Your models, engines, notes and settings live in one folder, apart from the program, so updates never touch them. Models are large (10 to 60 GB) and slow to download again, so use a real folder of your own: not a temporary place like AppData, and not a cloud-synced folder such as OneDrive, Dropbox, Google Drive or iCloud.\n\nSuggested: {}\n\nYou can move it later in Settings, Home folder.",
            suggested.display()
        ),
    )
}

/// The config.json a new home starts with: this computer only, Lightsmith's own port, Lamplight as the engine, and
/// Bob's model folders (bob_model_roots) to look in too.
pub fn starting_config(bob_models: &[String]) -> Value {
    serde_json::json!({
        "host": "127.0.0.1",
        "port": PORT,
        "modelSearchRoots": bob_models,
        "engine": "llamacpp",
        "llamacpp": { "port": 8091, "ctx": 32768, "args": ["-fa", "on", "-ctk", "q8_0", "-ctv", "q8_0"], "modelArgs": {}, "models": {} },
        "models": { "bob": "", "tinker": "", "ledger": "", "scout": "", "painter": "", "reviewer": "" },
        "readRoots": [],
        "readOnlyRoots": [],
        "projects": {},
        "remote": { "enabled": false, "passcode": "", "hosts": [], "bindAddress": "0.0.0.0" }
    })
}

/// config.json's port, else Lightsmith's own (PORT).
pub fn port_of(config_text: Option<&str>) -> u16 {
    config_text
        .and_then(|t| serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(t)).ok())
        .and_then(|v| v.get("port").and_then(Value::as_u64))
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(PORT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn machine(os: &str) -> Machine {
        let mut m = Machine::test();
        m.platform = os.into();
        m.home_dir = PathBuf::from("/u/me");
        m
    }

    struct Fake {
        files: BTreeMap<PathBuf, String>,
        dirs: Vec<PathBuf>,
        locked: Vec<PathBuf>,
    }
    impl Fake {
        fn new(files: &[(&str, &str)], dirs: &[&str]) -> Fake {
            Fake { files: files.iter().map(|(p, t)| (PathBuf::from(p), t.to_string())).collect(), dirs: dirs.iter().map(PathBuf::from).collect(), locked: vec![] }
        }
    }

    fn with<R>(f: &Fake, run: impl FnOnce(&Disk) -> R) -> R {
        let is_dir = |p: &Path| f.dirs.iter().any(|d| d.starts_with(p)) || f.files.keys().any(|k| k != p && k.starts_with(p));
        let exists = |p: &Path| f.files.contains_key(p) || is_dir(p);
        let read = |p: &Path| f.files.get(p).cloned().ok_or_else(|| "no such file".to_string());
        let writable = |p: &Path| !f.locked.iter().any(|l| l == p);
        let list = |p: &Path| {
            let mut names: Vec<String> = f.files.keys().chain(f.dirs.iter()).filter_map(|x| x.strip_prefix(p).ok()?.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned())).filter(|n| !n.is_empty()).collect();
            names.dedup();
            Some(names)
        };
        run(&Disk { exists: &exists, is_dir: &is_dir, read: &read, writable: &writable, list: &list })
    }

    #[test]
    fn home_json_beside_the_program_wins_and_a_bad_one_stops() {
        let m = machine("linux");
        let f = Fake::new(&[("/app/home.json", "\u{feff}{\"agentDir\":\"/data/home\",\"source\":\"installer\"}"), ("/u/me/.config/Bob/home.json", "{\"agentDir\":\"/other\"}")], &[]);
        let got = with(&f, |d| find_home(Path::new("/app"), &m, d));
        let Found::Here { agent_dir, config, source, .. } = got else { panic!("{got:?}") };
        assert_eq!((agent_dir, config, source.as_str()), (PathBuf::from("/data/home"), PathBuf::from("/data/home/config.json"), "installer"));

        let f = Fake::new(&[("/u/me/.config/Lightsmith/home.json", "[1]")], &[]);
        let Found::Problem(why) = with(&f, |d| find_home(Path::new("/app"), &m, d)) else { panic!() };
        assert!(why.contains("home.json") && why.contains("won't guess"), "{why}");
    }

    #[test]
    fn a_home_just_above_the_program_then_ask_and_never_bobs() {
        let m = machine("linux");
        let f = Fake::new(&[("/k/bob/config.json", "{}")], &["/k/inn"]);
        let Found::Here { agent_dir, config, .. } = with(&f, |d| find_home(Path::new("/k/lightsmith"), &m, d)) else { panic!() };
        assert_eq!((agent_dir, config), (PathBuf::from("/k"), PathBuf::from("/k/bob/config.json")));

        // Bob's pointer and Bob's old default folder are his: Lightsmith asks for its own home instead.
        let f = Fake::new(&[("/u/me/.config/Bob/home.json", "{\"agentDir\":\"/bobs\"}")], &["/u/me/.local/share/bob/inn"]);
        assert!(matches!(with(&f, |d| find_home(Path::new("/app"), &m, d)), Found::Ask { .. }));
        let f = Fake::new(&[("/u/me/.config/Bob/home.json", "{\"agentDir\":\"/bobs\"}"), ("/u/me/.config/Lightsmith/home.json", "{\"agentDir\":\"/mine\"}")], &[]);
        let Found::Here { agent_dir, .. } = with(&f, |d| find_home(Path::new("/app"), &m, d)) else { panic!() };
        assert_eq!(agent_dir, PathBuf::from("/mine"));
        // The first build's leftover in Bob's pointer, naming Lightsmith's suggested home: that home is used.
        let f = Fake::new(&[("/u/me/.config/Bob/home.json", "{\"agentDir\":\"/u/me/Lightsmith\"}")], &[]);
        let Found::Here { agent_dir, .. } = with(&f, |d| find_home(Path::new("/app"), &m, d)) else { panic!() };
        assert_eq!(agent_dir, PathBuf::from("/u/me/Lightsmith"));

        let f = Fake::new(&[], &[]);
        assert!(matches!(with(&f, |d| find_home(Path::new("/app"), &m, d)), Found::Ask { .. }));
        let mut m2 = machine("linux");
        m2.env.insert("BOB_AGENT_DIR".into(), "/env/home".into());
        let Found::Here { agent_dir, .. } = with(&f, |d| find_home(Path::new("/app"), &m2, d)) else { panic!() };
        assert_eq!(agent_dir, PathBuf::from("/env/home"));
    }

    #[test]
    fn a_waiting_move_comes_first() {
        let m = machine("linux");
        let f = Fake::new(&[("/app/home.json", "{\"agentDir\":\"/a\",\"moveTo\":\"/b\"}")], &[]);
        let Found::Move { home, file } = with(&f, |d| find_home(Path::new("/app"), &m, d)) else { panic!() };
        assert_eq!((text(&home, "moveTo").as_str(), file), ("/b", PathBuf::from("/app/home.json")));
    }

    #[test]
    fn home_json_is_written_beside_a_portable_copy_else_in_lightsmiths_own_app_data() {
        let m = machine("linux");
        let mut f = Fake::new(&[], &[]);
        assert_eq!(with(&f, |d| home_file_for(Path::new("/app"), &m, d)), PathBuf::from("/app/home.json"));
        f.locked.push(PathBuf::from("/app"));
        assert_eq!(with(&f, |d| home_file_for(Path::new("/app"), &m, d)), PathBuf::from("/u/me/.config/Lightsmith/home.json"));
        let mac = machine("darwin");
        let f = Fake::new(&[], &[]);
        assert_eq!(with(&f, |d| home_file_for(Path::new("/Applications/L.app/Contents/MacOS"), &mac, d)), PathBuf::from("/u/me/Library/Application Support/Lightsmith/home.json"));
    }

    #[test]
    fn folders_that_cannot_be_home_say_why() {
        let m = machine("linux");
        // home_problem resolves the folder as Node's path.resolve does (on Windows "/u/me" gets the current drive), so
        // the fake disk holds the same resolved paths.
        let r = |s: &str| crate::js::resolve(Path::new(s)).to_string_lossy().into_owned();
        let (stuff, file, old) = (r("/u/me/Stuff/a.txt"), r("/u/me/file"), r("/u/me/Old/inn"));
        let f = Fake::new(&[(stuff.as_str(), "x"), (file.as_str(), "x")], &[old.as_str()]);
        with(&f, |d| {
            assert_eq!(home_problem("", "", &m, d), "Pick a folder.");
            assert!(home_problem("relative/dir", "", &m, d).starts_with("Give the whole path"));
            assert!(home_problem("/", "", &m, d).starts_with("Pick a folder, not a whole drive"));
            assert!(home_problem("/u/me/.cache/x", "", &m, d).contains("clean-up tools"));
            assert!(home_problem("/u/me/Stuff", "", &m, d).contains("other things in it"));
            assert!(home_problem("/u/me/file", "", &m, d).contains("file, not a folder"));
            assert_eq!(home_problem("/u/me/Old", "", &m, d), "");
            assert_eq!(home_problem("/u/me/New/Lightsmith", "", &m, d), "");
            assert!(home_problem("/u/me/Old/sub", "/u/me/Old", &m, d).contains("inside your current home"));
        });
    }

    #[test]
    fn the_port_comes_from_config_json_else_lightsmiths_own() {
        assert_eq!(port_of(Some("{\"port\": 7790}")), 7790);
        assert_eq!(port_of(Some("not json")), 7787);
        assert_eq!(port_of(None), 7787);
        assert_eq!(starting_config(&[])["port"], 7787);
        assert_ne!(PORT, BOB_PORT);
    }

    #[test]
    fn bobs_models_are_found_by_reading_his_files_only() {
        let m = machine("linux");
        let f = Fake::new(
            &[("/u/me/.config/Bob/home.json", "{\"agentDir\":\"/bobs\"}"), ("/bobs/config.json", "{\"modelSearchRoots\":[\"/big/models\",\"/gone\"],\"bobModelsDir\":\"/bobs/models/bob\"}")],
            &["/bobs/models/bob", "/big/models"],
        );
        let roots = with(&f, |d| bob_model_roots(&m, d));
        // Joined here as on the computer it runs on (a backslash on Windows).
        let own = Path::new("/bobs").join("models").to_string_lossy().into_owned();
        assert_eq!(roots, vec![own, "/bobs/models/bob".into(), "/big/models".into()]);
        assert_eq!(starting_config(&roots)["modelSearchRoots"][2], "/big/models");
        // No Bob on this computer: nothing to add.
        assert!(with(&Fake::new(&[], &[]), |d| bob_model_roots(&m, d)).is_empty());
        // Bob's home can't be picked as Lightsmith's.
        let why = with(&f, |d| home_problem("/bobs", "", &m, d));
        assert!(why.contains("Bob's home folder"), "{why}");
        // A Bob pointer an earlier Lightsmith rewrote to its own home is not Bob's.
        let f = Fake::new(&[("/u/me/.config/Bob/home.json", "{\"agentDir\":\"/mine\"}"), ("/u/me/.config/Lightsmith/home.json", "{\"agentDir\":\"/mine\"}")], &["/mine/models"]);
        assert_eq!(with(&f, |d| bob_home(&m, d)), None);
    }
}
