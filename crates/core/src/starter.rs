// bob-core started by Lightsmith's window as the whole brain (--window): what Bob's app/light/start-core.mjs did
// before Node's brain loaded, in Rust, so no Node program is needed. It finds the home folder (home_find.rs), finishes
// a move of it that Settings left waiting, asks the first-run question through the window, and takes config.json's
// port. Then main.rs serves and says "ready".
//
// The window talks to it as it talked to start-core.mjs (crates/app/src/host.rs): one JSON object per line on stdout, each
// starting with "\u{1}bob ", so it can't be mistaken for a log line; answers come back on stdin as
// {"id": n, "value": ...}. When stdin ends, the window is gone, and so is bob-core.

use lightsmith_brain::config::Machine;
use lightsmith_brain::home_find::{self, Disk, Found};
use lightsmith_brain::shell::window::{self, Line};
use serde_json::{json, Map, Value};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a question to the window waits for its answer (start-core.mjs makeBridge: 10 minutes).
const ASK_WAIT: Duration = Duration::from_secs(600);

/// The line to and from the window: the brain's own (lightsmith_brain::shell::window), so the first-run questions here
/// and the routes that ask the window something (bring it to the front, restart, quit) share one id count, one writer
/// and one reader of stdin.
pub struct Bridge {
    /// Run when the window has gone, before the program ends: stops the engines the brain started.
    on_end: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    line: &'static Line,
}

impl Bridge {
    /// A line of its own (tests).
    #[cfg(test)]
    pub fn new(out: Box<dyn std::io::Write + Send>) -> Arc<Bridge> {
        Arc::new(Bridge { on_end: Mutex::new(None), line: Box::leak(Box::new(Line::new(out))) })
    }

    /// On this program's stdout (the brain's window line), with stdin read in the background; stdin's end ends the
    /// program.
    pub fn on_stdio() -> Arc<Bridge> {
        let b = Arc::new(Bridge { on_end: Mutex::new(None), line: window::attach_stdout() });
        let b2 = b.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                b2.answer(&line);
            }
            if let Some(f) = b2.on_end.lock().unwrap().take() {
                f();
            }
            std::process::exit(0);
        });
        b
    }

    /// What to do when the window has gone (the brain's engines stop).
    pub fn at_end(&self, f: impl FnOnce() + Send + 'static) {
        *self.on_end.lock().unwrap() = Some(Box::new(f));
    }

    pub fn tell(&self, v: Value) {
        self.line.tell(&v);
    }

    /// Asks the window and waits for its answer ("" when none comes in time).
    pub fn ask(&self, v: Value, wait: Duration) -> Value {
        self.line.ask(&v, wait).unwrap_or(json!(""))
    }

    /// One line from the window: the answer to a question asked, here or by a route.
    pub fn answer(&self, line: &str) {
        self.line.answer(line);
    }

    /// A message with up to two buttons: the index of the one pressed (0 when none was).
    pub fn message(&self, kind: &str, title: &str, message: &str, detail: &str, buttons: &[&str]) -> usize {
        let v = self.ask(json!({ "do": "message", "kind": kind, "title": title, "message": message, "detail": detail, "buttons": buttons }), ASK_WAIT);
        v.as_u64().unwrap_or(0) as usize
    }

    pub fn pick_folder(&self, title: &str) -> String {
        self.ask(json!({ "do": "pick", "folder": true, "title": title, "filters": [] }), ASK_WAIT).as_str().unwrap_or("").to_string()
    }

    /// Lightsmith can't go on: the window shows the text, then closes.
    pub fn problem(&self, text: &str) {
        self.tell(json!({ "do": "problem", "text": text }));
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Finds the home folder and fills in `opts` (the home, config.json's port), as start-core.mjs main did.
pub fn prepare(opts: &mut crate::Options, bridge: &Bridge) -> Result<(), String> {
    let exe_dir = std::env::var_os("BOB_APP_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)))
        .unwrap_or_default();
    let m = Machine::this_computer();
    let disk = Disk::real();
    let mut found = home_find::find_home(&exe_dir, &m, &disk);
    if let Found::Move { home, file } = &found {
        let file = if file.as_os_str().is_empty() { home_find::home_file_for(&exe_dir, &m, &disk) } else { file.clone() };
        finish_move(home, &file, bridge);
        found = home_find::find_home(&exe_dir, &m, &disk);
    }
    if let Found::Ask { home } = &found {
        let agent = ask_for_home(bridge, &m, &disk);
        let mut h = home.clone();
        h.insert("agentDir".into(), json!(agent.to_string_lossy()));
        let file = home_find::home_file_for(&exe_dir, &m, &disk);
        if let Err(e) = write_home(&file, &h) {
            bridge.message("error", "Lightsmith", &format!("Lightsmith couldn't note where your home folder is ({e}). It uses {} this time.", agent.display()), "", &["OK"]);
        }
        let config = h.get("config").and_then(Value::as_str).filter(|c| !c.is_empty()).map(PathBuf::from).unwrap_or_else(|| agent.join("config.json"));
        found = Found::Here { agent_dir: agent, config, source: String::new(), home: h };
    }
    let (agent_dir, config, source) = match found {
        Found::Here { agent_dir, config, source, .. } => (agent_dir, config, source),
        Found::Problem(why) => return Err(why),
        _ => return Err("Lightsmith couldn't work out where your home folder is.".into()),
    };
    std::fs::create_dir_all(&agent_dir).map_err(|e| format!("Lightsmith can't make its home folder {} ({e}).", agent_dir.display()))?;
    // Found without a pointer of Lightsmith's own (the first build's leftover in Bob's, or BOB_AGENT_DIR): note it in
    // Lightsmith's own pointer, never in Bob's.
    let own = home_find::home_file_for(&exe_dir, &m, &disk);
    if !exe_dir.join("home.json").exists() && !home_find::own_pointer(&m).exists() && own != home_find::bob_pointer(&m) {
        let _ = write_home(&own, &Map::from_iter([("agentDir".to_string(), json!(agent_dir.to_string_lossy()))]));
    }
    if !config.exists() {
        if let Some(d) = config.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text = serde_json::to_string_pretty(&home_find::starting_config(&home_find::bob_model_roots(&m, &disk))).unwrap_or_default();
        std::fs::write(&config, text).map_err(|e| format!("Lightsmith can't save {} ({e}).", config.display()))?;
    } else if !home_find::is_bob_home(&agent_dir, &m, &disk) {
        // A home made by an earlier Lightsmith: off Bob's port, and Bob's model folders added once.
        if let Ok(t) = std::fs::read_to_string(&config) {
            if let Some(next) = side_by_side(&t, &home_find::bob_model_roots(&m, &disk)) {
                let _ = std::fs::write(&config, next);
            }
        }
    }
    // The brain reads its home from these, as Node's did (Home::from_env), and so do the programs it starts.
    std::env::set_var("BOB_AGENT_DIR", &agent_dir);
    std::env::set_var("BOB_CONFIG", &config);
    std::env::set_var("BOB_APP_DIR", &exe_dir);
    if !source.is_empty() {
        std::env::set_var("BOB_SOURCE", &source);
    }
    opts.home = Some(agent_dir);
    opts.listen = free_or_spare(home_find::port_of(std::fs::read_to_string(&config).ok().as_deref()), &|p| std::net::TcpListener::bind(("127.0.0.1", p)).is_ok());
    // The brain's settings (config.rs, BOB_PORT) follow the port actually used, so links and hooks point here.
    if opts.listen != 0 {
        std::env::set_var("BOB_PORT", opts.listen.to_string());
    }
    bridge.tell(json!({ "do": "starting", "port": opts.listen }));
    Ok(())
}

/// bob-core --wake: opens Lightsmith, minimized, when a schedule is due and it isn't open. Says what it did. It asks
/// nothing, moves nothing and changes no file.
pub fn wake() -> String {
    let Some(exe_dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) else { return "Lightsmith's folder wasn't found.".into() };
    let m = Machine::this_computer();
    let Found::Here { agent_dir, config, .. } = home_find::find_home(&exe_dir, &m, &Disk::real()) else { return "Lightsmith isn't set up yet.".into() };
    let port = home_find::port_of(std::fs::read_to_string(&config).ok().as_deref());
    if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(800)).is_ok() {
        return "Lightsmith is open; nothing to do.".into();
    }
    let env = |k: &str| match k {
        "BOB_AGENT_DIR" => Some(agent_dir.to_string_lossy().into_owned()),
        "BOB_CONFIG" => Some(config.to_string_lossy().into_owned()),
        "BOB_APP_DIR" => Some(exe_dir.to_string_lossy().into_owned()),
        _ => std::env::var(k).ok(),
    };
    let Ok(home) = lightsmith_brain::Home::from_env(&env) else { return "Lightsmith's home folder couldn't be read.".into() };
    let cfg = lightsmith_brain::config::load(&home, &m);
    if !lightsmith_brain::wake_task::due(&cfg, &m, lightsmith_brain::js::now_ms()) {
        return "Nothing is due.".into();
    }
    let app = exe_dir.join(format!("lightsmith{}", std::env::consts::EXE_SUFFIX));
    match std::process::Command::new(&app).args(["--minimized", "--port", &port.to_string()]).current_dir(&exe_dir).spawn() {
        Ok(_) => "Opened Lightsmith for a due schedule.".into(),
        Err(e) => format!("Lightsmith couldn't be opened ({e})."),
    }
}

/// Lightsmith's config.json, changed so Lightsmith can sit beside Bob: Bob's port (7777) becomes Lightsmith's own,
/// and Bob's model folders are added to modelSearchRoots the first time (when the key isn't there yet). None: no
/// change. Only Lightsmith's own file is ever changed.
pub fn side_by_side(config_text: &str, bob_models: &[String]) -> Option<String> {
    let mut v: Value = serde_json::from_str(config_text.strip_prefix('\u{feff}').unwrap_or(config_text)).ok()?;
    let o = v.as_object_mut()?;
    let mut changed = false;
    if o.get("port").and_then(Value::as_u64) == Some(u64::from(home_find::BOB_PORT)) {
        o.insert("port".into(), json!(home_find::PORT));
        changed = true;
    }
    if !o.contains_key("modelSearchRoots") && !bob_models.is_empty() {
        o.insert("modelSearchRoots".into(), json!(bob_models));
        changed = true;
    }
    changed.then(|| serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// The port to listen on: the one asked for when it is free, else a free one near it, else any free port (0). Never
/// Bob's port.
pub fn free_or_spare(port: u16, free: &dyn Fn(u16) -> bool) -> u16 {
    let want = if port == home_find::BOB_PORT { home_find::PORT } else { port };
    std::iter::once(want).chain((1..=20u16).map(|k| want.saturating_add(k))).find(|p| *p != home_find::BOB_PORT && free(*p)).unwrap_or(0)
}

fn write_home(file: &Path, home: &Map<String, Value>) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(file, serde_json::to_string_pretty(home).unwrap_or_default())
}

/// home-setup.cjs askForHome: the suggested folder, or one you pick that can be a home. Cancel keeps the suggestion.
fn ask_for_home(bridge: &Bridge, m: &Machine, disk: &Disk) -> PathBuf {
    let suggested = home_find::suggested_home(m);
    let (title, message, detail) = home_find::ask_text(&suggested);
    loop {
        let use_it = format!("Use {}", suggested.display());
        if bridge.message("question", &title, &message, &detail, &[&use_it, "Choose another folder"]) != 1 {
            return suggested;
        }
        let picked = bridge.pick_folder("Choose a home folder for Lightsmith");
        if picked.is_empty() {
            continue;
        }
        let mut dir = PathBuf::from(&picked);
        let mut why = home_find::home_problem(&picked, "", m, disk);
        // A folder with other things in it gets a folder of its own inside, so your models stay apart from your files.
        if why.contains("other things in it") {
            dir = dir.join("Lightsmith");
            why = home_find::home_problem(&dir.to_string_lossy(), "", m, disk);
        }
        if why.is_empty() {
            let cloud = home_find::synced(&dir.to_string_lossy());
            if cloud.is_empty() {
                return dir;
            }
            let w = bridge.message("warning", "Lightsmith", &format!("That is a {cloud} folder"), &home_find::cloud_warning(cloud, m), &["Choose another folder", "Use it anyway"]);
            if w == 1 {
                return dir;
            }
            continue;
        }
        bridge.message("warning", "Lightsmith", "Not that folder", &why, &["OK"]);
    }
}

/// home-setup.cjs finishMove: Settings noted a move of the home in home.json; copy everything to the new folder, then
/// point at it. The old folder is removed only once every file is across, so a power cut midway loses nothing.
fn finish_move(home: &Map<String, Value>, file: &Path, bridge: &Bridge) {
    let s = |k: &str| home.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (from, to) = (PathBuf::from(s("agentDir")), PathBuf::from(s("moveTo")));
    let note = |text: String| {
        if let Some(d) = file.parent() {
            let _ = std::fs::write(d.join("move-status.txt"), text);
        }
    };
    bridge.tell(json!({ "do": "busy", "html": format!("<b>Moving your home folder</b><p>From {}<br>to {}.</p><p>This takes a while with large models. Leave Lightsmith open until it is done.</p>", from.display(), to.display()) }));
    let moved = move_home(&from, &to);
    let mut next = home.clone();
    next.remove("moveTo");
    match moved {
        Ok(renamed) => {
            next.insert("agentDir".into(), json!(to.to_string_lossy()));
            let cfg = s("config");
            if let Ok(rest) = Path::new(&cfg).strip_prefix(&from) {
                next.insert("config".into(), json!(to.join(rest).to_string_lossy()));
            }
            let _ = write_home(file, &next);
            if !renamed {
                let _ = std::fs::remove_dir_all(&from);
            }
            note(format!("moved {} -> {}", from.display(), to.display()));
            bridge.tell(json!({ "do": "busy-done" }));
        }
        Err(e) => {
            let _ = write_home(file, &next);
            note(format!("move failed: {e}"));
            bridge.tell(json!({ "do": "busy-done" }));
            bridge.message(
                "error",
                "Lightsmith",
                &format!("Lightsmith couldn't move your home folder to {}: {e}", to.display()),
                &format!("Everything is still in {}, and Lightsmith carries on from there. The half-copied folder can be deleted.", from.display()),
                &["OK"],
            );
        }
    }
}

/// Moves a home folder: one rename on the same drive, else a copy checked file by file. Ok(true) when renamed.
pub fn move_home(from: &Path, to: &Path) -> Result<bool, String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    if std::fs::remove_dir(to).is_ok() && std::fs::rename(from, to).is_ok() {
        return Ok(true);
    }
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    copy_tree(from, to).map_err(|e| e.to_string())?;
    if count_files(to) < count_files(from) {
        return Err("not every file came across".into());
    }
    Ok(false)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            std::fs::create_dir_all(&dst)?;
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

fn count_files(d: &Path) -> usize {
    std::fs::read_dir(d).map(|r| r.flatten().map(|e| if e.path().is_dir() { count_files(&e.path()) } else { 1 }).sum()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);
    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn lightsmith_stays_off_bobs_port_and_takes_a_spare_one_when_its_own_is_busy() {
        assert_eq!(free_or_spare(7787, &|_| true), 7787);
        assert_eq!(free_or_spare(7777, &|_| true), 7787);
        assert_eq!(free_or_spare(7787, &|p| p != 7787), 7788);
        assert_eq!(free_or_spare(7776, &|p| p > 7778), 7779);
        assert_eq!(free_or_spare(7787, &|_| false), 0);
    }

    #[test]
    fn an_older_home_moves_off_bobs_port_and_learns_bobs_model_folders_once() {
        let bob = vec!["/bobs/models".to_string()];
        let v: Value = serde_json::from_str(&side_by_side("{\"port\":7777,\"engine\":\"llamacpp\"}", &bob).unwrap()).unwrap();
        assert_eq!((v["port"].as_u64(), v["modelSearchRoots"][0].as_str(), v["engine"].as_str()), (Some(7787), Some("/bobs/models"), Some("llamacpp")));
        // Already done, or a port the owner chose: no change.
        assert_eq!(side_by_side("{\"port\":7787,\"modelSearchRoots\":[]}", &bob), None);
        assert_eq!(side_by_side("{\"port\":9000}", &[]), None);
        assert_eq!(side_by_side("not json", &bob), None);
    }

    #[test]
    fn a_question_goes_out_tagged_and_its_answer_comes_back_by_id() {
        let out = Out::default();
        let b = Bridge::new(Box::new(out.clone()));
        let b2 = b.clone();
        let asker = std::thread::spawn(move || b2.message("question", "T", "M", "D", &["Yes", "No"]));
        let line = loop {
            let t = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
            if !t.is_empty() {
                break t;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let m: Value = serde_json::from_str(line.trim().strip_prefix(window::TAG).expect("tagged")).unwrap();
        assert_eq!((m["do"].as_str(), m["buttons"].clone()), (Some("message"), json!(["Yes", "No"])));
        b.answer("not json");
        b.answer(&json!({ "id": m["id"], "value": 1 }).to_string());
        assert_eq!(asker.join().unwrap(), 1);
    }

    #[test]
    fn a_move_copies_everything_or_renames() {
        let root = std::env::temp_dir().join(format!("bob-core-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("old/inn/bob")).unwrap();
        std::fs::write(root.join("old/inn/bob/settings.json"), "{}").unwrap();
        std::fs::write(root.join("old/config.json"), "{}").unwrap();
        assert_eq!(move_home(&root.join("old"), &root.join("new")), Ok(true));
        assert!(root.join("new/inn/bob/settings.json").is_file() && !root.join("old").exists());
        assert_eq!(count_files(&root.join("new")), 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
