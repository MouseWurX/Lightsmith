// Gaming mode on its own (Dec 6 2026, the owner's spec):
//   "Gaming mode switches on by itself when a game launches, even mid-job: pause the reply, park the job, free the
//    card and RAM, and resume 10 seconds after the game closes."
//   "Game plugins (for example Star Citizen) get a setting that keeps a small brain running during play, overriding
//    One brain. GUPPI places that small brain on each PC (CPU, locked RAM, or a slice of the card) based on what the
//    game leaves free."
//
// Off unless `gamingAuto` is true ("Gaming mode when a game starts"), as everything new. Every WATCH_EVERY the
// running programs are listed and checked against
//   - the program names game plugins list in plugin.json ("games": ["StarCitizen.exe"]), and
//   - the folders game stores install into (Steam's steamapps/common, Epic Games, GOG, Xbox, Roberts Space Industries
//     and a few more), with their launchers, crash reporters and installers left out.
// A game seen: the running job is paused (it carries on from its last finished step), new jobs wait, and the engine
// stops, so the graphics card and RAM are the game's. The game gone for RESUME_AFTER (10 s): the paused jobs go back in
// line and the next one loads its model again.
//
// A game plugin whose id is in `keepModelWhilePlaying` keeps a small model during play, even with Single model on:
// the Gaming role's model (Settings, Model roles). After SETTLE (the game has loaded and taken its memory) GUPPI reads
// what is free and places it (place_small): wholly on the card when the game leaves room for it there, else on the
// processor with its memory locked in RAM when there is plenty to spare, else on the processor. Chats then run on it;
// the paused job still waits for the game to close. Nothing fits: chats wait too, and a note says why.
//
// Everything that touches the computer goes through `Host`, so the tests drive the whole thing with fakes.

use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

/// How often the running programs are listed while the switch is on.
pub const WATCH_EVERY: Duration = Duration::from_secs(3);
/// How long a game must be gone before the jobs carry on (the owner: 10 seconds).
pub const RESUME_AFTER: Duration = Duration::from_secs(10);
/// How long a game is given to load and take its memory before GUPPI places the small model beside it.
pub const SETTLE: Duration = Duration::from_secs(45);
/// The chat memory the small model gets while you play (sessions.js DEFAULT_CTX.light).
pub const PLAY_CTX: u64 = crate::place::GAMING_CTX;
const GIB: f64 = 1073741824.0;

pub fn on(cfg: &Value) -> bool {
    cfg["gamingAuto"] == true
}

/// A running program: its file name and full path, as the computer gives them.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub name: String,
    pub path: String,
}

/// A game plugin as Gaming mode reads it: its name, the program names that mean it runs, and whether it keeps a small
/// model during play.
#[derive(Debug, Clone, PartialEq)]
pub struct GamePlugin {
    pub id: String,
    pub name: String,
    pub exes: Vec<String>,
    pub keep_model: bool,
}

/// The installed plugins that name their games (<agentDir>/plugins/<id>/plugin.json, "games"). Only the keys read here
/// are looked at; the Plugins page checks the rest.
pub fn game_plugins(cfg: &Value) -> Vec<GamePlugin> {
    let keep: Vec<&str> = cfg["keepModelWhilePlaying"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let Some(dir) = cfg["agentDir"].as_str().filter(|d| !d.is_empty()) else { return vec![] };
    let Ok(rd) = std::fs::read_dir(Path::new(dir).join("plugins")) else { return vec![] };
    let mut out = vec![];
    for e in rd.flatten() {
        let Ok(t) = std::fs::read_to_string(e.path().join("plugin.json")) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')) else { continue };
        let exes: Vec<String> = v["games"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_lowercase).collect()).unwrap_or_default();
        let id = v["id"].as_str().unwrap_or("").to_string();
        if exes.is_empty() || id.is_empty() || e.file_name().to_string_lossy() != id {
            continue;
        }
        let keep_model = keep.contains(&id.as_str());
        out.push(GamePlugin { name: v["name"].as_str().unwrap_or(&id).to_string(), id, exes, keep_model });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// A game seen running.
#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    pub name: String,
    /// The game plugin that named it, if one did.
    pub plugin: Option<String>,
    pub keep_model: bool,
}

/// Folders game stores install games into ('/' and lower case).
const LIBRARIES: &[&str] = &["/steamapps/common/", "/epic games/", "/gog galaxy/games/", "/gog games/", "/xboxgames/", "/roberts space industries/", "/riot games/", "/ea games/", "/ubisoft game launcher/games/"];
/// Inside those: the stores' own programs, shared runtimes and tools, which are not games.
const NOT_GAMES_DIRS: &[&str] = &["/epic games/launcher/", "/rsi launcher/", "/steamworks shared/", "/steamvr/", "/riot client/", "/_commonredist/", "/redist/", "/directx/", "/easyanticheat/", "/battleye/"];
const NOT_GAMES_NAMES: &[&str] = &["crash", "launcher", "setup", "redist", "unins", "install", "report", "helper", "easyanticheat", "battleye", "dxsetup", "dotnet", "updater", "cefprocess", "webhelper"];

/// The game among these programs: one a game plugin names first, else one running from a game store's folder.
pub fn spot(procs: &[Proc], plugins: &[GamePlugin]) -> Option<Game> {
    for p in procs {
        let n = p.name.to_lowercase();
        if let Some(g) = plugins.iter().find(|g| g.exes.iter().any(|e| *e == n)) {
            return Some(Game { name: g.name.clone(), plugin: Some(g.id.clone()), keep_model: g.keep_model });
        }
    }
    procs.iter().find_map(|p| {
        let path = p.path.replace('\\', "/").to_lowercase();
        let name = p.name.to_lowercase();
        let lib = LIBRARIES.iter().find_map(|l| path.find(l).map(|i| i + l.len()))?;
        if NOT_GAMES_DIRS.iter().any(|d| path.contains(d)) || NOT_GAMES_NAMES.iter().any(|w| name.contains(w)) {
            return None;
        }
        // The game's own folder name, as written: steamapps/common/<Game>/...
        let orig = p.path.replace('\\', "/");
        let folder = orig.get(lib..).unwrap_or("").split('/').next().unwrap_or("").to_string();
        let name = if folder.is_empty() || folder.contains('.') { p.name.trim_end_matches(".exe").to_string() } else { folder };
        Some(Game { name, plugin: None, keep_model: false })
    })
}

/// Seeing a game come and go: on at once, off once it has been gone RESUME_AFTER.
#[derive(Debug, Clone)]
pub struct Watch {
    pub playing: Option<Game>,
    gone_since: Option<Instant>,
    pub grace: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Started(Game),
    Closed(Game),
}

impl Default for Watch {
    fn default() -> Self {
        Watch { playing: None, gone_since: None, grace: RESUME_AFTER }
    }
}

impl Watch {
    pub fn tick(&mut self, now: Instant, seen: Option<Game>) -> Option<Change> {
        match (&self.playing, seen) {
            (None, Some(g)) => {
                self.playing = Some(g.clone());
                self.gone_since = None;
                Some(Change::Started(g))
            }
            (Some(_), Some(_)) => {
                self.gone_since = None;
                None
            }
            (Some(g), None) => {
                let since = *self.gone_since.get_or_insert(now);
                if now.duration_since(since) >= self.grace {
                    let g = g.clone();
                    self.playing = None;
                    self.gone_since = None;
                    Some(Change::Closed(g))
                } else {
                    None
                }
            }
            (None, None) => None,
        }
    }
}

/// What the game leaves free, read after it settles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub ram_total: f64,
    pub ram_free: f64,
    /// The graphics card's free memory (0: none, or it can't be read).
    pub card_free: f64,
    /// Whether memory can be locked here at all (not on Android or ARM Linux; engine/extras.rs lock_room).
    pub can_lock: bool,
}

/// Where GUPPI puts the small model during play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// Wholly on the graphics card, in the room the game leaves.
    Card,
    /// On the processor; `lock` keeps its memory in RAM so the game's own memory use can't push it to disk.
    Ram { lock: bool },
}

impl Place {
    pub fn words(self) -> &'static str {
        match self {
            Place::Card => "the GPU",
            Place::Ram { lock: true } => "the CPU, locked in RAM",
            Place::Ram { lock: false } => "the CPU",
        }
    }
}

/// Room kept for the game on the card (its use climbs as scenes change) and in RAM.
pub const CARD_SPARE: f64 = 1.5 * GIB;
pub const RAM_SPARE: f64 = 2.0 * GIB;
/// RAM left after locking: at least this, and an eighth of the computer's.
pub const LOCK_SPARE: f64 = 4.0 * GIB;

/// place_small: `need` is the small model's file, its chat memory and working room. `gaming_card` is Settings' "GPU use
/// while gaming" (auto, never, always): never keeps it off the card.
pub fn place_small(need: f64, room: Room, gaming_card: &str) -> Option<Place> {
    if need <= 0.0 {
        return None;
    }
    if gaming_card != "never" && room.card_free >= need + CARD_SPARE {
        return Some(Place::Card);
    }
    let left = room.ram_free - need;
    if room.can_lock && left >= LOCK_SPARE.max(room.ram_total / 8.0) {
        return Some(Place::Ram { lock: true });
    }
    (left >= RAM_SPARE).then_some(Place::Ram { lock: false })
}

/// The Gaming role's model (sessions.js sessionBrains' gaming slot), without Single model's override: a game plugin's
/// keep setting is the owner's ask for a small model even then. None when the role is cleared.
pub fn small_model(cfg: &Value) -> Option<String> {
    let g = &cfg["sessionBrains"]["gaming"];
    match g.as_str() {
        Some("") => None,
        Some(m) if !m.to_lowercase().contains("e4b") => Some(m.to_string()),
        _ => Some("qwen3-4b".to_string()),
    }
}

/// What Gaming mode does to the computer: the desk, the engine, the computer's lists. Tests pass a fake.
pub trait Host: Send + Sync {
    /// The settings now.
    fn cfg(&self) -> Value;
    /// The programs running now.
    fn processes(&self) -> Vec<Proc>;
    /// What is free now.
    fn room(&self) -> Room;
    /// Bytes the small model needs (file, chat memory at PLAY_CTX, working room), when it can be told.
    fn need(&self, cfg: &Value, model: &str) -> Option<f64>;
    /// New jobs wait and the running one is paused; gives the ids paused.
    fn park(&self, game: &str) -> Vec<String>;
    /// The engine stops: the card and RAM are free.
    fn free(&self);
    /// Chats run on this model in this place from now on (loaded at once).
    fn play(&self, cfg: &Value, model: &str, place: Place) -> Result<(), String>;
    /// The game closed: the small model goes, new jobs may start, and these paused jobs go back in line.
    fn end(&self, parked: &[String]);
    /// A line for the chat and the status.
    fn note(&self, line: &str);
}

/// Gaming mode's state between ticks.
#[derive(Default)]
pub struct Gaming {
    pub watch: Watch,
    parked: Vec<String>,
    started: Option<Instant>,
    placed: bool,
}

impl Gaming {
    /// One look. Returns what changed, for the log and the tests.
    pub fn tick(&mut self, host: &dyn Host, now: Instant) -> Option<Change> {
        let cfg = host.cfg();
        let seen = if on(&cfg) { spot(&host.processes(), &game_plugins(&cfg)) } else { None };
        // Turned off mid-game: as if it closed, at once.
        if !on(&cfg) {
            self.watch.grace = Duration::ZERO;
        } else {
            self.watch.grace = RESUME_AFTER;
        }
        let change = self.watch.tick(now, seen);
        match &change {
            Some(Change::Started(g)) => {
                self.parked = host.park(&g.name);
                host.free();
                self.started = Some(now);
                self.placed = false;
                let job = if self.parked.is_empty() { "" } else { " Your job is paused and carries on 10 seconds after the game closes." };
                host.note(&format!("Gaming mode is on while you play {}. The GPU and RAM are free for the game.{job}", g.name));
            }
            Some(Change::Closed(g)) => {
                host.end(&std::mem::take(&mut self.parked));
                self.started = None;
                host.note(&format!("{} closed. Gaming mode is off.", g.name));
            }
            None => {}
        }
        if let (Some(g), Some(t0), false) = (self.watch.playing.clone(), self.started, self.placed) {
            if g.keep_model && now.duration_since(t0) >= SETTLE {
                self.placed = true;
                self.place(host, &cfg, &g);
            }
        }
        change
    }

    fn place(&self, host: &dyn Host, cfg: &Value, g: &Game) {
        let Some(model) = small_model(cfg) else {
            host.note("No model is set for the Gaming role, so chats wait until you finish playing.");
            return;
        };
        let Some(need) = host.need(cfg, &model) else {
            host.note(&format!("{model} isn't on this computer, so chats wait until you finish playing."));
            return;
        };
        let gc = cfg["gamingCard"].as_str().unwrap_or("auto");
        match place_small(need, host.room(), gc) {
            Some(p) => match host.play(cfg, &model, p) {
                Ok(()) => host.note(&format!("GUPPI placed {model} on {} beside {}. Chats work while you play.", p.words(), g.name)),
                Err(e) => host.note(&format!("{model} didn't start beside {} ({e}), so chats wait until you finish.", g.name)),
            },
            None => host.note(&format!("{} leaves too little free memory for a small model, so chats wait until you finish.", g.name)),
        }
    }
}

// ---------------------------------------------------------------- the real computer

/// The programs running now, with their full paths where the computer gives them.
pub fn processes() -> Vec<Proc> {
    imp::processes()
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Proc;
    pub fn processes() -> Vec<Proc> {
        let Ok(rd) = std::fs::read_dir("/proc") else { return vec![] };
        let mut out = vec![];
        for e in rd.flatten() {
            let pid = e.file_name();
            if !pid.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            // Proton games show as wine programs: their first argument is the game's .exe path.
            let first = std::fs::read(e.path().join("cmdline")).ok().and_then(|c| c.split(|b| *b == 0).next().map(|a| String::from_utf8_lossy(a).into_owned())).unwrap_or_default();
            let exe = std::fs::read_link(e.path().join("exe")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let path = if first.to_lowercase().ends_with(".exe") || exe.is_empty() { first } else { exe };
            if path.is_empty() {
                continue;
            }
            let name = path.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string();
            out.push(Proc { name, path });
        }
        out
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Proc;
    pub fn processes() -> Vec<Proc> {
        let Ok(o) = std::process::Command::new("ps").args(["-axo", "comm="]).output() else { return vec![] };
        String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(|p| Proc { name: p.rsplit('/').next().unwrap_or(p).to_string(), path: p.to_string() }).collect()
    }
}

#[cfg(windows)]
mod imp {
    use super::Proc;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

    fn wide(s: &[u16]) -> String {
        let n = s.iter().position(|c| *c == 0).unwrap_or(s.len());
        String::from_utf16_lossy(&s[..n])
    }

    pub fn processes() -> Vec<Proc> {
        let mut out = vec![];
        // SAFETY: plain Win32 calls on handles this function opens and closes; buffers are sized as the calls ask.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let name = wide(&e.szExeFile);
                let mut path = String::new();
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                if !h.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0 {
                        path = String::from_utf16_lossy(&buf[..len as usize]);
                    }
                    CloseHandle(h);
                }
                out.push(Proc { name, path });
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        out
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    pub fn processes() -> Vec<super::Proc> {
        vec![]
    }
}

/// Free memory on an NVIDIA card through nvidia-smi (0 when there is none or it doesn't answer).
pub fn card_free(out: &dyn crate::outside::Outside) -> f64 {
    let a: Vec<String> = ["--query-gpu=memory.free", "--format=csv,noheader,nounits"].iter().map(|s| s.to_string()).collect();
    out.run("nvidia-smi", &a, Duration::from_secs(5)).and_then(|t| t.lines().next().and_then(|l| l.trim().parse::<f64>().ok())).map(|mib| mib * 1048576.0).unwrap_or(0.0)
}

/// Gaming mode on this computer: the brain's settings, the chat desk and its engine.
pub struct Live {
    brain: crate::Brain,
}

impl Live {
    fn desk(&self) -> &crate::agent::live::Desk {
        self.brain.desk()
    }
}

impl Host for Live {
    fn cfg(&self) -> Value {
        self.brain.cfg()
    }
    fn processes(&self) -> Vec<Proc> {
        processes()
    }
    fn room(&self) -> Room {
        let m = &self.brain.machine;
        let arm = m.arch.contains("arm") || m.arch.contains("aarch64");
        Room { ram_total: m.total_mem.unwrap_or(0) as f64, ram_free: (m.free_mem)().unwrap_or(0) as f64, card_free: card_free(self.brain.outside.as_ref()), can_lock: !(m.platform == "android" || (m.platform == "linux" && arm)) }
    }
    fn need(&self, cfg: &Value, model: &str) -> Option<f64> {
        let f = crate::engine::args::resolve(cfg, model).ok()?;
        let bytes = std::fs::metadata(&f.gguf).ok()?.len() as f64;
        let per = crate::engine::gguf::info(&f.gguf).and_then(|i| i.shape).map(|s| s.per_token);
        crate::place::need_bytes(bytes, per, PLAY_CTX as f64, &crate::engine::extras::sv(&["-ctk", "q8_0", "-ctv", "q8_0"]), "")
    }
    fn park(&self, game: &str) -> Vec<String> {
        self.desk().park_for_game(game)
    }
    fn free(&self) {
        self.brain.stop_engines();
        // The routines' small model on the engine beside the main one goes too.
        if let Some(r) = self.brain.routines.get() {
            r.engines.beside.stop();
        }
    }
    fn play(&self, _cfg: &Value, model: &str, place: Place) -> Result<(), String> {
        let o = match place {
            Place::Card => crate::engine::Opts { ctx: Some(PLAY_CTX), cpu: true, card: Some("whole".into()), lock: false, embed: false },
            Place::Ram { lock } => crate::engine::Opts { ctx: Some(PLAY_CTX), cpu: true, card: Some("none".into()), lock, embed: false },
        };
        let link = self.desk().link();
        link.set_play(Some((model.to_string(), o)));
        let r = link.ensure(model, Some(PLAY_CTX), &mut |_, _| {});
        if r.is_err() {
            link.set_play(None);
            return r;
        }
        self.desk().release_game_hold();
        Ok(())
    }
    fn end(&self, parked: &[String]) {
        let link = self.desk().link();
        link.set_play(None);
        link.stop();
        self.desk().game_over(parked);
    }
    fn note(&self, line: &str) {
        self.desk().broadcast(json!({ "type": "announce", "text": line }));
    }
}

/// Starts Gaming mode's watch on its own thread for this brain. It lists programs only while the switch is on.
pub fn start(b: &crate::Brain) {
    let host = Live { brain: b.twin() };
    let log = b.home.data_dir.join("conductor").join("gaming.jsonl");
    let _ = std::thread::Builder::new().name("gaming-watch".into()).spawn(move || {
        let mut g = Gaming::default();
        loop {
            std::thread::sleep(WATCH_EVERY);
            if let Some(c) = g.tick(&host, Instant::now()) {
                let _ = std::fs::create_dir_all(log.parent().unwrap_or(Path::new(".")));
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
                    use std::io::Write;
                    let _ = writeln!(f, "{}", log_line(&c, crate::js::now_ms() as i64));
                }
            }
        }
    });
}

/// A one-line record of each change, for the log beside the conductor's (data/conductor/gaming.jsonl).
pub fn log_line(change: &Change, at_ms: i64) -> String {
    let (what, g) = match change {
        Change::Started(g) => ("started", g),
        Change::Closed(g) => ("closed", g),
    };
    json!({ "at": at_ms, "game": g.name, "plugin": g.plugin, what: true }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn p(path: &str) -> Proc {
        Proc { name: path.replace('\\', "/").rsplit('/').next().unwrap().to_string(), path: path.into() }
    }

    #[test]
    fn games_are_found_by_plugin_name_or_store_folder_and_launchers_are_not() {
        let sc = GamePlugin { id: "star-citizen".into(), name: "Star Citizen".into(), exes: vec!["starcitizen.exe".into()], keep_model: true };
        let procs = vec![p(r"C:\Windows\explorer.exe"), p(r"D:\Roberts Space Industries\StarCitizen\LIVE\Bin64\StarCitizen.exe")];
        let g = spot(&procs, &[sc.clone()]).unwrap();
        assert_eq!((g.name.as_str(), g.plugin.as_deref(), g.keep_model), ("Star Citizen", Some("star-citizen"), true));
        // Without the plugin, its store folder still says it is a game.
        assert_eq!(spot(&procs, &[]).unwrap().name, "StarCitizen");
        let steam = vec![p(r"C:\Program Files (x86)\Steam\steamapps\common\Elden Ring\Game\eldenring.exe")];
        assert_eq!(spot(&steam, &[]).unwrap().name, "Elden Ring");
        let linux = vec![p("/home/u/.local/share/Steam/steamapps/common/Hades II/Hades2.exe")];
        assert_eq!(spot(&linux, &[]).unwrap().name, "Hades II");
        for not in [
            r"C:\Program Files (x86)\Steam\steam.exe",
            r"C:\Program Files (x86)\Steam\steamapps\common\Steamworks Shared\_CommonRedist\vcredist\vc_redist.x64.exe",
            r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe",
            r"C:\Program Files\Roberts Space Industries\RSI Launcher\RSI Launcher.exe",
            r"C:\Program Files (x86)\Steam\steamapps\common\Elden Ring\Game\start_protected_game_crashhandler.exe",
        ] {
            assert_eq!(spot(&[p(not)], &[]), None, "{not}");
        }
    }

    #[test]
    fn a_game_starts_at_once_and_closes_after_ten_seconds_gone() {
        let t0 = Instant::now();
        let g = Game { name: "X".into(), plugin: None, keep_model: false };
        let mut w = Watch::default();
        assert_eq!(w.tick(t0, None), None);
        assert_eq!(w.tick(t0, Some(g.clone())), Some(Change::Started(g.clone())));
        assert_eq!(w.tick(t0 + Duration::from_secs(3), Some(g.clone())), None);
        assert_eq!(w.tick(t0 + Duration::from_secs(6), None), None);
        // Back within ten seconds (a loading screen that restarts the program): still playing.
        assert_eq!(w.tick(t0 + Duration::from_secs(12), Some(g.clone())), None);
        assert_eq!(w.tick(t0 + Duration::from_secs(15), None), None);
        assert_eq!(w.tick(t0 + Duration::from_secs(24), None), None);
        assert_eq!(w.tick(t0 + Duration::from_secs(25), None), Some(Change::Closed(g)));
        assert!(w.playing.is_none());
    }

    #[test]
    fn guppi_places_the_small_model_where_the_game_leaves_room() {
        let need = 3.0 * GIB;
        let room = |card: f64, ram: f64| Room { ram_total: 32.0 * GIB, ram_free: ram * GIB, card_free: card * GIB, can_lock: true };
        assert_eq!(place_small(need, room(6.0, 8.0), "auto"), Some(Place::Card));
        assert_eq!(place_small(need, room(6.0, 8.0), "never"), Some(Place::Ram { lock: true }));
        assert_eq!(place_small(need, room(2.0, 8.0), "auto"), Some(Place::Ram { lock: true }));
        assert_eq!(place_small(need, room(2.0, 5.5), "auto"), Some(Place::Ram { lock: false }));
        assert_eq!(place_small(need, Room { can_lock: false, ..room(2.0, 8.0) }, "auto"), Some(Place::Ram { lock: false }));
        assert_eq!(place_small(need, room(2.0, 4.0), "auto"), None);
    }

    #[test]
    fn the_gaming_role_model_is_kept_even_with_single_model_on() {
        assert_eq!(small_model(&json!({ "oneBrain": true })).as_deref(), Some("qwen3-4b"));
        assert_eq!(small_model(&json!({ "sessionBrains": { "gaming": "phi5:mini" } })).as_deref(), Some("phi5:mini"));
        assert_eq!(small_model(&json!({ "sessionBrains": { "gaming": "" } })), None);
    }

    #[derive(Default)]
    struct Fake {
        cfg: Mutex<Value>,
        procs: Mutex<Vec<Proc>>,
        did: Mutex<Vec<String>>,
        room: Option<Room>,
    }
    impl Host for Fake {
        fn cfg(&self) -> Value {
            self.cfg.lock().unwrap().clone()
        }
        fn processes(&self) -> Vec<Proc> {
            self.procs.lock().unwrap().clone()
        }
        fn room(&self) -> Room {
            self.room.unwrap()
        }
        fn need(&self, _: &Value, _: &str) -> Option<f64> {
            Some(3.0 * GIB)
        }
        fn park(&self, game: &str) -> Vec<String> {
            self.did.lock().unwrap().push(format!("park {game}"));
            vec!["job1".into()]
        }
        fn free(&self) {
            self.did.lock().unwrap().push("free".into());
        }
        fn play(&self, _: &Value, model: &str, place: Place) -> Result<(), String> {
            self.did.lock().unwrap().push(format!("play {model} on {}", place.words()));
            Ok(())
        }
        fn end(&self, parked: &[String]) {
            self.did.lock().unwrap().push(format!("end {}", parked.join(",")));
        }
        fn note(&self, line: &str) {
            self.did.lock().unwrap().push(format!("note {line}"));
        }
    }

    #[test]
    fn a_game_parks_the_job_frees_memory_and_the_job_carries_on_after_it_closes() {
        let f = Fake { cfg: Mutex::new(json!({ "gamingAuto": true })), ..Default::default() };
        let mut g = Gaming::default();
        let t0 = Instant::now();
        assert_eq!(g.tick(&f, t0), None);
        *f.procs.lock().unwrap() = vec![p(r"C:\XboxGames\Forza\Content\forza.exe")];
        assert!(matches!(g.tick(&f, t0 + Duration::from_secs(3)), Some(Change::Started(_))));
        f.procs.lock().unwrap().clear();
        assert_eq!(g.tick(&f, t0 + Duration::from_secs(60)), None);
        assert!(matches!(g.tick(&f, t0 + Duration::from_secs(70)), Some(Change::Closed(_))));
        let did = f.did.lock().unwrap().clone();
        assert_eq!(did[0], "park Forza");
        assert_eq!(did[1], "free");
        assert!(did[2].starts_with("note Gaming mode is on while you play Forza."), "{did:?}");
        assert_eq!(did[3], "end job1");
        // Off: nothing is listed or done.
        let off = Fake { cfg: Mutex::new(json!({})), procs: Mutex::new(vec![p(r"C:\XboxGames\Forza\Content\forza.exe")]), ..Default::default() };
        assert_eq!(Gaming::default().tick(&off, t0), None);
        assert!(off.did.lock().unwrap().is_empty());
    }

    #[test]
    fn a_game_plugin_that_keeps_a_model_gets_it_placed_once_the_game_settles() {
        let dir = std::env::temp_dir().join(format!("ls-gaming-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/star-citizen")).unwrap();
        std::fs::write(dir.join("plugins/star-citizen/plugin.json"), r#"{ "id": "star-citizen", "name": "Star Citizen", "version": "0.2.0", "games": ["StarCitizen.exe"] }"#).unwrap();
        let cfg = json!({ "gamingAuto": true, "oneBrain": true, "agentDir": dir.to_string_lossy(), "keepModelWhilePlaying": ["star-citizen"] });
        let f = Fake { cfg: Mutex::new(cfg), room: Some(Room { ram_total: 32.0 * GIB, ram_free: 9.0 * GIB, card_free: 1.0 * GIB, can_lock: true }), ..Default::default() };
        *f.procs.lock().unwrap() = vec![p(r"D:\RSI\StarCitizen\LIVE\Bin64\StarCitizen.exe")];
        let mut g = Gaming::default();
        let t0 = Instant::now();
        g.tick(&f, t0);
        g.tick(&f, t0 + Duration::from_secs(30));
        assert!(!f.did.lock().unwrap().iter().any(|d| d.starts_with("play")));
        g.tick(&f, t0 + SETTLE);
        g.tick(&f, t0 + SETTLE + Duration::from_secs(3));
        let did = f.did.lock().unwrap().clone();
        assert_eq!(did.iter().filter(|d| d.starts_with("play")).collect::<Vec<_>>(), vec!["play qwen3-4b on the CPU, locked in RAM"]);
        assert!(did.last().unwrap().contains("GUPPI placed qwen3-4b on the CPU, locked in RAM beside Star Citizen"), "{did:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
