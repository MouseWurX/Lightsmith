//! "Switch to Gaming when a game starts" (game-switch.js, game-guard.js and card-busy.js readCardUse; `gameSwitch`, on
//! unless switched off). When another program takes a real share of the graphics card, the running job is put aside
//! in Tasks (not cancelled), every model leaves the card, and the Gaming session is picked. When the program has let
//! the card go for two readings in a row, Normal comes back and the job carries on from its last finished step.
//!
//! The Gaming lock (POST /api/gaming-lock) does the same by hand and stays until it is turned off.
//!
//! Needs an NVIDIA card: nvidia-smi names the programs. On Linux it lists only programs that compute on the card, so a
//! game there is seen only when it does. A card that can't be read never counts as a game, so elsewhere nothing
//! happens and the Gaming session is picked by hand.
//!
//! Lightsmith's differences from Bob's: jobs put aside wait for the game to close whatever their size; a model doesn't
//! leave Gaming by itself while the game still runs; Windows' memory counters (slow to ask) are read less often once
//! the programs on the card stop changing; and a restart during a game still comes back to Normal after it.

use crate::outside::Outside;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::time::Duration;

/// game-switch.js GAME_WATCH_MS and GAME_GONE_READS.
const WATCH: Duration = Duration::from_secs(5);
const GONE_READS: u32 = 2;
/// card-busy.js NEED_MB (card-guard.js HELD_MB): less than this on the card is an overlay or a browser, not a game.
const HELD_MB: f64 = 2048.0;
/// How soon Windows' counters are asked again for the same programs: at first, and at most.
const SIZES_FIRST_MS: i64 = 10_000;
const SIZES_MOST_MS: i64 = 60_000;
/// A computer without nvidia-smi is asked this often after three tries.
const UNREADABLE_MS: i64 = 300_000;

/// game-switch.js gameSwitchOn.
pub fn on(cfg: &Value) -> bool {
    cfg.get("gameSwitch") != Some(&Value::Bool(false))
}

fn locked(cfg: &Value) -> bool {
    cfg.get("gamingLock") == Some(&Value::Bool(true))
}

fn gaming(cfg: &Value) -> bool {
    crate::status::current_session(cfg)["id"] == "light"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Enter,
    Leave,
}

/// What is carried between readings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub in_game: bool,
    pub gone_reads: u32,
}

/// game-switch.js gameStep: what a reading means. `held`: a game holds the card now.
pub fn step(cfg: &Value, held: bool, s: State) -> (Option<Act>, State) {
    if !on(cfg) {
        return (None, State::default());
    }
    if held {
        if s.in_game || locked(cfg) {
            return (None, State { gone_reads: 0, ..s });
        }
        return (Some(Act::Enter), State { in_game: true, gone_reads: 0 });
    }
    if !s.in_game {
        return (None, s);
    }
    let gone = s.gone_reads + 1;
    if gone < GONE_READS {
        return (None, State { gone_reads: gone, ..s });
    }
    (Some(Act::Leave), State::default())
}

// ---------------------------------------------------------------- what holds the card (card-busy.js, game-guard.js)

/// One program on the card.
#[derive(Debug, Clone, PartialEq)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
    pub mb: f64,
}

/// Never a game: Lightsmith and its engines (OWN, OURS), other AI tools (ENGINE_NAMES, AI_TOOLS), and Windows itself,
/// overlays, launchers and browsers (SYSTEM).
fn never_a_game(name: &str) -> bool {
    use std::sync::LazyLock;
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?i)^(?:lightsmith|lightsmith-.*|bob-core|bob|electron|node|llama-.*|rpc-server|sd-server|sd|sd-cli|whisper-server|whisper-cli|piper|ollama|ollama_llama_server|",
            r"python|python3|python3?\.\d+|pythonw|py|",
            r"explorer|dwm|csrss|shellhost|shellexperiencehost|startmenuexperiencehost|searchhost|searchapp|crossdeviceresume|lockapp|textinputhost|applicationframehost|widgets|widgetservice|systemsettings|gamebar|gamebarftserver|xboxgamebar.*|phoneexperiencehost|translucenttb|parsecd|amdrssrcext|radeonsoftware|amdow|nvidia overlay|nvcontainer|nvidia share|nvidia web helper|msedge|msedgewebview2|chrome|firefox|brave|opera|claude|discord|steamwebhelper|onedrive|teams|ms-teams|slack|spotify|windowsterminal|openconsole|conhost|powershell|pwsh|cmd|code|cursor|notepad|photos|msteams|whatsapp|telegram|zoom|nvidia app|steam|epicgameslauncher|battle\.net|ea desktop|galaxyclient|",
            r"xorg|xwayland|gnome-shell|kwin_.*|plasmashell)$"
        ))
        .unwrap()
    });
    RE.is_match(name)
}

fn base_name(path: &str) -> String {
    let n = path.trim().replace('\\', "/");
    let n = n.rsplit('/').next().unwrap_or("");
    let cut = n.len().saturating_sub(4);
    if n.is_char_boundary(cut) && n[cut..].eq_ignore_ascii_case(".exe") { n[..cut].to_string() } else { n.to_string() }
}

/// nvidia-smi's list (`pid, process_name, used_memory`) without the programs that are never a game. A size it can't
/// tell ([N/A], as on Windows) is 0; a name it isn't allowed to see is empty.
fn parse_apps(text: &str) -> Vec<Holder> {
    let mut out: Vec<Holder> = Vec::new();
    for l in text.lines() {
        let Some((pid, rest)) = l.split_once(',') else { continue };
        let Some((name, mb)) = rest.rsplit_once(',') else { continue };
        let Ok(pid) = pid.trim().parse::<u32>() else { continue };
        let name = if name.trim().starts_with('[') { String::new() } else { base_name(name) };
        if never_a_game(&name) || out.iter().any(|h| h.pid == pid) {
            continue;
        }
        out.push(Holder { pid, name, mb: mb.trim().parse().unwrap_or(0.0) });
    }
    out
}

/// card-busy.js PS: Windows' "GPU Process Memory" counter (Task Manager's Dedicated GPU memory), a line a program.
const COUNTERS: &str = "$ErrorActionPreference='SilentlyContinue'; (Get-Counter '\\GPU Process Memory(*)\\Dedicated Usage').CounterSamples | Where-Object { $_.CookedValue -gt 0 } | ForEach-Object { if ($_.InstanceName -match 'pid_(\\d+)_') { $p=[int]$matches[1]; $n=(Get-Process -Id $p).ProcessName; \"$p,$n,$([math]::Round($_.CookedValue/1MB))\" } }";

/// card-busy.js parseWinGpuMem.
fn parse_counters(text: &str) -> Vec<Holder> {
    let mut out: Vec<Holder> = Vec::new();
    for l in text.lines() {
        let mut p = l.trim().splitn(2, ',');
        let (Some(pid), Some(rest)) = (p.next().and_then(|x| x.parse::<u32>().ok()), p.next()) else { continue };
        let Some((name, mb)) = rest.rsplit_once(',') else { continue };
        let Ok(mb) = mb.parse::<f64>() else { continue };
        match out.iter_mut().find(|h| h.pid == pid) {
            Some(h) => h.mb += mb,
            None => out.push(Holder { pid, name: name.to_string(), mb }),
        }
    }
    out
}

fn smi(out: &dyn Outside, query: &str) -> Option<String> {
    out.run("nvidia-smi", &[query.to_string(), "--format=csv,noheader,nounits".into()], Duration::from_secs(3))
}

/// Reads what holds the card, asking no more than it must so a game isn't slowed down.
#[derive(Default)]
pub struct Reader {
    pids: Vec<u32>,
    sizes: Vec<Holder>,
    sizes_at: i64,
    sizes_every: i64,
    misses: u32,
    missed_at: i64,
}

impl Reader {
    /// game-guard.js gameOnCard: the game holding the card ("Name, 6.2 GB"), "" for none, None when the card can't be
    /// read.
    pub fn held(&mut self, out: &dyn Outside, windows: bool, now: i64) -> Option<String> {
        if self.misses >= 3 && now - self.missed_at < UNREADABLE_MS {
            return None;
        }
        let Some(text) = smi(out, "--query-compute-apps=pid,process_name,used_memory") else {
            self.misses += 1;
            self.missed_at = now;
            return None;
        };
        self.misses = 0;
        let mut apps = parse_apps(&text);
        if windows && !apps.is_empty() && apps.iter().all(|a| a.mb <= 0.0) {
            self.fill_sizes(out, &mut apps, now);
        }
        let top = apps.into_iter().filter(|a| a.mb >= HELD_MB && !never_a_game(&a.name)).max_by(|a, b| a.mb.total_cmp(&b.mb));
        Some(top.map_or(String::new(), |h| {
            let name: String = if h.name.is_empty() { "another program".into() } else { h.name.chars().take(40).collect() };
            format!("{name}, {:.1} GB", h.mb / 1024.0)
        }))
    }

    /// Windows' own figures for programs nvidia-smi can't size, used only when they add up to no more than the card.
    fn fill_sizes(&mut self, out: &dyn Outside, apps: &mut [Holder], now: i64) {
        let mut pids: Vec<u32> = apps.iter().map(|a| a.pid).collect();
        pids.sort_unstable();
        let same = pids == self.pids;
        if !same || now - self.sizes_at >= self.sizes_every {
            self.sizes_every = if same { (self.sizes_every * 2).min(SIZES_MOST_MS) } else { SIZES_FIRST_MS };
            self.pids = pids;
            self.sizes_at = now;
            let total = smi(out, "--query-gpu=memory.total").and_then(|t| t.lines().next()?.trim().parse::<f64>().ok()).filter(|t| *t > 0.0).unwrap_or(f64::INFINITY);
            let args = ["-NoProfile", "-NonInteractive", "-Command", COUNTERS].map(String::from);
            let rows = out.run("powershell.exe", &args, Duration::from_secs(8)).map(|t| parse_counters(&t)).unwrap_or_default();
            self.sizes = if rows.iter().map(|r| r.mb).sum::<f64>() <= total { rows } else { Vec::new() };
        }
        for a in apps.iter_mut() {
            if let Some(r) = self.sizes.iter().find(|r| r.pid == a.pid) {
                a.mb = r.mb;
                if a.name.is_empty() {
                    a.name = r.name.clone();
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the switch itself

/// game-switch.js enterLine and leaveLine.
fn enter_line(game: &str) -> String {
    format!("A game started ({game}), so Lightsmith switched to Gaming. Models are off the graphics card, and any running job waits in Tasks until the game closes.")
}
const LEAVE_LINE: &str = "The game closed, so Lightsmith is back in Normal and waiting jobs carry on.";
const FREE_LINE: &str = "The graphics card is free, so Lightsmith is back in Normal and waiting jobs carry on.";

fn save(b: &Brain, patch: Value) -> Option<Value> {
    let mut s = crate::config::Settings::open(&b.home, &b.machine);
    s.save(&patch).ok()?;
    Some(crate::status::current_session(&s.cfg))
}

/// brain-loading.js gameMode(true) and setGamingLock(true): the session is saved first, so no job starts in the old one;
/// then the running job is put aside and everything leaves the card.
fn go(b: &Brain, patch: Value, by: &str, picked: &str, line: &str) -> bool {
    let desk = b.desk();
    let Some(view) = save(b, patch) else { return false };
    desk.put_aside();
    desk.wait_for_turns(Duration::from_secs(8));
    let link = desk.link();
    link.drop_beside();
    link.unload_all();
    desk.session_switched();
    desk.broadcast(json!({ "type": "session", "session": view, "by": by, "pickedBy": picked, "line": line }));
    desk.broadcast(json!({ "type": "brain" }));
    true
}

/// Back to Normal: the jobs put aside go on.
fn back(b: &Brain, patch: Value, by: &str, picked: &str, line: &str) {
    let desk = b.desk();
    let Some(view) = save(b, patch) else { return };
    desk.session_switched();
    desk.broadcast(json!({ "type": "session", "session": view, "by": by, "pickedBy": picked, "line": line }));
}

/// The watcher's memory.
#[derive(Default)]
pub struct Watch {
    state: Option<State>,
    reader: Reader,
    probed_at: i64,
}

impl Watch {
    /// One look at the card (game-switch.js tick), and gamingProbe for jobs waiting on Gaming with no game about.
    pub fn tick(&mut self, b: &Brain, now: i64) {
        let cfg = b.cfg();
        let desk = b.desk();
        if !on(&cfg) {
            self.state = None;
            desk.set_game_on(false);
        } else if let Some(held) = self.reader.held(b.outside.as_ref(), b.machine.platform == "win32", now) {
            // Gaming picked by the app before a restart ends with the game too.
            let was = self.state.unwrap_or(State { in_game: gaming(&cfg) && !locked(&cfg) && cfg["sessionBy"] == "bob", gone_reads: 0 });
            let (act, next) = step(&cfg, !held.is_empty(), was);
            self.state = Some(next);
            desk.set_game_on(next.in_game);
            match act {
                Some(Act::Enter) => {
                    crate::logbook::log(&cfg, "session", &format!("a game holds the graphics card ({held}): Gaming"));
                    go(b, json!({ "session": "light", "sessionBy": "bob" }), "game", "bob", &enter_line(&held));
                }
                // A lock pressed by hand, or a session picked since, is left alone.
                Some(Act::Leave) if gaming(&cfg) && !locked(&cfg) => {
                    crate::logbook::log(&cfg, "session", "the game let the graphics card go: back to Normal");
                    back(b, json!({ "session": "normal", "sessionBy": "bob" }), "game", "bob", LEAVE_LINE);
                }
                _ => {}
            }
        }
        // brain-loading.js gamingProbe: once a minute.
        let waits = super::auto_session::on(&cfg) && gaming(&cfg) && !locked(&cfg) && !desk.game_on() && desk.waits_on_gaming(&cfg);
        if waits && now - self.probed_at >= 60_000 {
            self.probed_at = now;
            if super::auto_session::card_busy(super::auto_session::read_card(b.outside.as_ref())) == Some(false) {
                back(b, json!({ "session": "normal", "sessionBy": "bob" }), "game", "bob", FREE_LINE);
            }
        }
    }
}

/// game-switch.js startGameSwitch.
pub fn start_timer(b: &Brain) {
    let me = b.twin();
    let _ = std::thread::Builder::new().name("game-switch".into()).spawn(move || {
        let mut w = Watch::default();
        loop {
            std::thread::sleep(WATCH);
            w.tick(&me, crate::js::now_ms() as i64);
        }
    });
}

/// POST /api/gaming-lock { on } (server.js, brain-loading.js setGamingLock): Gaming, held until it is turned off.
pub fn post_gaming_lock(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Gaming can only be changed on this computer.");
    }
    let on = c.body.as_ref().is_some_and(|x| x["on"] == true);
    if on {
        go(b, json!({ "gamingLock": true, "session": "light", "sessionBy": "you" }), "lock", "you", "");
    } else {
        back(b, json!({ "gamingLock": false, "session": "normal", "sessionBy": "you" }), "lock", "you", "");
    }
    b.desk().broadcast(json!({ "type": "gaming-lock", "on": on }));
    Reply::ok(json!({ "on": on, "session": crate::status::current_session(&b.cfg()) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Card {
        apps: Mutex<Option<String>>,
        counters: String,
        asked: Mutex<Vec<String>>,
    }
    impl Outside for Card {
        fn run(&self, file: &str, args: &[String], _: Duration) -> Option<String> {
            self.asked.lock().unwrap().push(file.to_string());
            match file {
                "nvidia-smi" if args[0].contains("compute-apps") => self.apps.lock().unwrap().clone(),
                "nvidia-smi" => Some("16376\n".into()),
                _ => Some(self.counters.clone()),
            }
        }
        fn get(&self, _: &str, _: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
            Err("no web".into())
        }
    }
    fn card(apps: Option<&str>, counters: &str) -> Card {
        Card { apps: Mutex::new(apps.map(String::from)), counters: counters.into(), asked: Mutex::new(vec![]) }
    }

    #[test]
    fn the_rule_enters_once_and_leaves_after_two_readings() {
        let cfg = json!({});
        let (a, s) = step(&cfg, true, State::default());
        assert_eq!((a, s.in_game), (Some(Act::Enter), true));
        assert_eq!(step(&cfg, true, s), (None, s));
        let (a, s) = step(&cfg, false, s);
        assert_eq!((a, s.gone_reads), (None, 1));
        // Back within one reading: still the same game.
        assert_eq!(step(&cfg, true, s).1.gone_reads, 0);
        assert_eq!(step(&cfg, false, s), (Some(Act::Leave), State::default()));
        assert_eq!(step(&json!({ "gameSwitch": false }), true, State::default()).0, None);
        assert_eq!(step(&json!({ "gamingLock": true }), true, State::default()).0, None);
    }

    #[test]
    fn a_game_is_a_program_of_someone_elses_with_two_gb_or_more() {
        let hold = |apps: &str| Reader::default().held(&card(Some(apps), ""), false, 0);
        assert_eq!(hold("11, /games/StarCitizen, 6349\n12, /usr/bin/firefox, 3000\n"), Some("StarCitizen, 6.2 GB".into()));
        assert_eq!(hold("11, C:\\x\\Small.exe, 900\n"), Some(String::new()));
        assert_eq!(hold("1, /opt/llama-server, 9000\n2, python3.12, 5000\n3, C:\\L\\lightsmith.exe, 4000\n4, C:\\L\\bob-core.exe, 4000\n"), Some(String::new()));
        assert_eq!(hold(""), Some(String::new()));
        assert_eq!(Reader::default().held(&card(None, ""), false, 0), None);
    }

    #[test]
    fn windows_sizes_come_from_its_counters_and_are_not_asked_every_time() {
        let c = card(Some("40, C:\\Games\\Big, Game.exe, [N/A]\n41, [Insufficient Permissions], [N/A]\n"), "40,Big Game,1000\r\n41,Guarded,3072\r\n41,Guarded,1024\r\n");
        let mut r = Reader::default();
        let asks = |c: &Card| c.asked.lock().unwrap().iter().filter(|x| *x == "powershell.exe").count();
        assert_eq!(r.held(&c, true, 0), Some("Guarded, 4.0 GB".into()));
        assert_eq!(r.held(&c, true, 5_000), Some("Guarded, 4.0 GB".into()));
        assert_eq!(asks(&c), 1);
        r.held(&c, true, 10_000);
        r.held(&c, true, 25_000);
        assert_eq!(asks(&c), 2);
        r.held(&c, true, 30_000);
        assert_eq!(asks(&c), 3);
        // Figures that can't be true (more than the card) are not used.
        let c = card(Some("40, a.exe, [N/A]\n"), "40,a,16000\n50,b,16000\n");
        assert_eq!(Reader::default().held(&c, true, 0), Some(String::new()));
    }

    #[test]
    fn a_computer_without_nvidia_smi_is_left_alone() {
        let c = card(None, "");
        let mut r = Reader::default();
        for i in 0..20 {
            assert_eq!(r.held(&c, false, i * 5_000), None);
        }
        assert_eq!(c.asked.lock().unwrap().len(), 3);
    }
}
