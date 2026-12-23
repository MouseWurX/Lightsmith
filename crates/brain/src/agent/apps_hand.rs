// The "Open and use apps" Hand (Bob's hands-apps.js): the model opens apps from the Start menu (the Applications
// folder on a Mac, the app menu on Linux), reads a window (the names of its buttons, fields and menus, through the
// system's accessibility interface) and clicks, types or presses keys in it. Every action shows a card and waits for a
// click, unless "Work without asking" is on.
//
// How it works: a small helper runs while the Hand uses apps and talks JSON lines over its standard input and output
// ({"id":..,"op":..} in, {"id":..,"ok":true,...} out, and {"event":..} lines of its own). The helpers are Bob's own
// files, built in under crates/brain/data/ and written out to the data folder when the Hand first starts one:
//   Windows  bob-apps.ps1        Windows PowerShell 5.1 and UI Automation
//   Mac      bob-apps-mac.js     JavaScript for Automation (macOS Accessibility through System Events), a trial
//   Linux    bob-apps-linux.py   AT-SPI (the Linux accessibility bus), with xdotool on X11 or ydotool on Wayland, a trial
// It prefers the app's own controls (press a button, set a field's text) over moving the mouse. While it acts, a red
// bar sits across the top of the screen, and moving the mouse or pressing Esc stops it at once: the helper drops out
// and says so ({"event":"stopped"}), the job's "Allow the rest of this job" for apps ends, and the rest of the job is
// refused this Hand.
//
// Never: terminals and script hosts (the Run Hand's job), admin tools, password managers, sign-in and security
// prompts, password fields, or Lightsmith's own window (so it can never approve its own cards). "Don't send anything
// out" (a hard limit, on by default) keeps it from typing, pressing keys, clicking by place or clicking Send in
// browsers, mail and chat apps.
//
// The helper is behind `Helper`: `Driver` starts the real one through `Spawner` (unit tests pass a fake process), and
// the tools take any `Helper` (unit tests pass a fake helper), so no test starts PowerShell, osascript or Python.
// The helper stops after 2 minutes unused, when the Hand goes off, and when the job is stopped while it works.
//
// Not ported: the check by eye after an action and app_look's ask (eyes.js): they need a vision model's answer, so the
// result says it wasn't checked, with the reason. Stop everything has no hook in Rust yet (`stop_helper` is ready for
// it), and cards still waiting when the mouse is taken back (brain.denyHands) cannot happen here: a card and an
// action never run at the same time in one job.

use super::{unsupported, Built, Env};
use crate::hands;
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

pub const TOOLS: &[&str] = &["open_app", "app_look", "app_act"];
/// AppsDriver idleMs: the helper (and its red bar) stops after 2 minutes unused.
pub const IDLE: Duration = Duration::from_secs(120);
/// AppsDriver request timeoutMs.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
/// open_app: how long to wait for a new window, a try at a time (openWaitMs, openWaitTries).
const OPEN_WAIT: Duration = Duration::from_millis(500);
const OPEN_TRIES: u32 = 16;

/// Bob's three helpers, the same files (only the words they show on screen changed), written out when needed.
pub const HELPER_WIN: &str = include_str!("../../data/bob-apps.ps1");
pub const HELPER_MAC: &str = include_str!("../../data/bob-apps-mac.js");
pub const HELPER_LINUX: &str = include_str!("../../data/bob-apps-linux.py");

// ---------------------------------------------------------------- the blocked lists

/// Process names (without .exe, lower case) never looked at, clicked in or opened.
pub const BLOCKED_PROCESSES: &[&str] = &[
    // Terminals and script hosts: running things is the Run Hand's job, with its own checks.
    "cmd", "powershell", "pwsh", "powershell_ise", "windowsterminal", "wt", "conhost", "openconsole", "wsl", "bash", "wscript", "cscript", "mshta",
    // Admin and system tools.
    "regedit", "mmc", "taskmgr", "msconfig", "gpedit", "secpol", "compmgmt", "diskmgmt", "eventvwr", "services", "perfmon", "resmon", "systempropertiesadvanced", "useraccountcontrolsettings", "netplwiz", "lusrmgr", "control", "sysdm",
    // Sign-in, security and password prompts.
    "consent", "credentialuibroker", "logonui", "lockapp", "sechealthui", "securityhealthsystray", "securityhealthhost", "msmpeng", "smartscreen", "useraccountbroker",
    // Password managers.
    "keepass", "keepassxc", "1password", "bitwarden", "dashlane", "lastpass", "enpass", "nordpass", "roboform", "keeper", "protonpass",
    // This app (and Bob's, and Electron).
    "lightsmith", "bob", "electron",
];
/// A Mac and Linux: terminals and shells, admin and system tools, sign-in and password prompts, keychains. The Mac and
/// Linux helpers keep their own copy of the ones on their computer (two locks, not one).
pub const BLOCKED_PROCESSES_UNIX: &[&str] = &[
    "terminal", "iterm2", "warp", "ghostty", "alacritty", "kitty", "wezterm", "wezterm-gui", "gnome-terminal", "gnome-terminal-server", "konsole", "xterm", "uxterm", "tilix", "xfce4-terminal", "terminator", "foot", "ptyxis", "kgx", "lxterminal", "mate-terminal", "qterminal", "sh", "zsh", "fish", "dash", "sudo", "su", "pkexec", "osascript", "script editor", "automator",
    "activity monitor", "disk utility", "system settings", "system preferences", "console", "directory utility", "gnome-system-monitor", "plasma-systemmonitor", "ksysguard", "gparted", "gnome-disks", "synaptic", "timeshift",
    "securityagent", "coreservicesuiagent", "loginwindow", "universalaccessauthwarn", "polkit-gnome-authentication-agent-1", "polkit-kde-authentication-agent-1", "lxpolkit", "ssh-askpass", "gcr-prompter", "gnome-shell",
    "keychain access", "passwords", "seahorse", "kwalletmanager", "kwalletmanager5", "1password 7", "proton pass",
];
/// Terminals and shells on every computer: commands go through the Run Hand instead.
const TERMINALS: &[&str] = &[
    "cmd", "powershell", "pwsh", "powershell_ise", "windowsterminal", "wt", "conhost", "openconsole", "wsl", "bash", "wscript", "cscript", "mshta", "terminal", "iterm2", "warp", "ghostty", "alacritty", "kitty", "wezterm", "wezterm-gui", "gnome-terminal", "gnome-terminal-server", "konsole", "xterm", "uxterm", "tilix", "xfce4-terminal", "terminator", "foot", "ptyxis", "kgx", "lxterminal", "mate-terminal", "qterminal", "sh", "zsh", "fish", "dash", "osascript", "script editor", "automator",
];
/// Window titles that are never touched, whatever the app.
const BLOCKED_TITLE: &str = r"\b(password|passphrase|credential|windows security|user account control|sign[- ]?in to windows|bitlocker|recovery key|2fa|two[- ]factor|one[- ]time code|authentication required|unlock keyring|keychain|filevault)\b";
/// Start menu names never opened (the same tools by their everyday names).
const BLOCKED_APP_NAME: &str = r"\b(command prompt|powershell|terminal|registry editor|task manager|computer management|disk management|group policy|local security policy|services|event viewer|system configuration|resource monitor|performance monitor|user accounts|credential manager|windows security|bitlocker|recovery|reset this pc|control panel|wsl|ubuntu|debian|keepass|1password|bitwarden|dashlane|lastpass|enpass|nordpass|roboform|keeper|proton pass|iterm2?|xterm|uxterm|konsole|alacritty|wezterm|tilix|ghostty|script editor|automator|activity monitor|disk utility|keychain access|system settings|system preferences|system monitor|gparted|seahorse|passwords and keys|kwallet|synaptic|timeshift)\b";
/// Whole names only (they are ordinary words inside other apps' names).
const BLOCKED_APP_EXACT: &str = r"^(console|passwords|settings|warp|kitty|terminator|disks|foot)$";

/// "Don't send anything out": apps where typing or a Send button sends things off the computer. In these the Hand
/// may look and click around, but not type, press keys, click by place, or click Send, Post, Upload or Share.
const SEND_PROCESSES: &str = r"^(chrome|msedge|firefox|brave|opera|opera_gx|vivaldi|arc|iexplore|outlook|olk|hxoutlook|thunderbird|mailspring|discord|slack|teams|ms-teams|telegram|whatsapp|signal|zoom|skype|messenger|element|thunderbird|safari|mail|messages|facetime|google chrome|microsoft edge|microsoft outlook|microsoft teams|zoom\.us|google-chrome|google-chrome-stable|chromium|chromium-browser|firefox-esr|firefox-bin|brave-browser|microsoft-edge|epiphany|falkon|konqueror|evolution|geary|kmail|telegram-desktop|signal-desktop|element-desktop|zoom|teams-for-linux)$";
const SEND_BUTTON: &str = r"\b(send|post|submit|upload|share|publish|reply|tweet|comment|attach)\b";

/// Lightsmith's wording where Bob's named itself or its persona (house.rs TOOLS has each pair).
pub const OWN_WINDOW: &str = "That's Lightsmith's own window. It never clicks its own buttons.";
pub const RED_BAR: &str = "A red bar shows while Lightsmith is in control; move the mouse or press Esc to stop it.";

fn proc_name(w: &Value) -> String {
    super::jsre::replace(r"\.exe$", "", &js::string_or_empty(w.get("process")).to_lowercase(), "")
}

/// sendOutBlock: why "Don't send anything out" refuses this action in this window ('' when it doesn't).
pub fn send_out_block(cfg: &Value, w: Option<&Value>, action: &str, name: &str, id: &str) -> String {
    let Some(w) = w else { return String::new() };
    if !hands::limit_on(cfg, "sendOut") {
        return String::new();
    }
    if !super::jsre::test(SEND_PROCESSES, "", &proc_name(w)) {
        return String::new();
    }
    let what = format!("{} can send things off this computer, and \"Don't send anything out\" is on (Settings, Hands)", js::string(w.get("process")));
    match action {
        "type" | "keys" => format!("{what}, so Bob doesn't type or press keys there."),
        "click_at" => format!("{what}, so Bob doesn't click by place there (he can't tell what is under the pointer); click by name instead."),
        "click" if super::jsre::test(SEND_BUTTON, "i", &format!("{name} {id}")) => format!("{what}, so Bob doesn't click that."),
        _ => String::new(),
    }
}

/// blockedWindow: why this window is never touched ('' when it may be).
pub fn blocked_window(w: Option<&Value>, own_pids: &[u32]) -> String {
    let Some(w) = w.filter(|w| js::truthy(Some(w))) else { return "That window is gone.".into() };
    let p = proc_name(w);
    let pid = js::number(w.get("pid"));
    if own_pids.iter().any(|o| f64::from(*o) == pid) {
        return OWN_WINDOW.into();
    }
    if BLOCKED_PROCESSES.contains(&p.as_str()) || BLOCKED_PROCESSES_UNIX.contains(&p.as_str()) {
        if TERMINALS.contains(&p.as_str()) {
            return "Terminals are off limits to the Apps hand. Commands go through the Run hand, which shows the exact command.".into();
        }
        if matches!(p.as_str(), "lightsmith" | "bob" | "electron") {
            return OWN_WINDOW.into();
        }
        return format!("{} is off limits (admin, security or password app).", js::string(w.get("process")));
    }
    if super::jsre::test(BLOCKED_TITLE, "i", &js::string_or_empty(w.get("title"))) {
        return "That window looks like a password or security prompt, so Bob leaves it to you.".into();
    }
    String::new()
}

/// blockedApp: why an app by this name is never opened ('' when it may be).
pub fn blocked_app(name: &str) -> String {
    if super::jsre::test(BLOCKED_APP_NAME, "i", name) || super::jsre::test(BLOCKED_APP_EXACT, "i", js::trim(name)) {
        return format!("{name} is off limits to the Apps hand.");
    }
    String::new()
}

// ---------------------------------------------------------------- keys and text

/// keysFor: a key or combination as the helpers read it (the Windows SendKeys form), or why it is refused. No Windows
/// key and no Ctrl+Alt combinations. Cmd (a Mac's Command key) is Ctrl: the Mac helper presses Command for Ctrl.
pub fn keys_for(combo: &str) -> Result<String, String> {
    let squashed: String = combo.to_lowercase().chars().filter(|c| !js::is_js_space(*c)).collect();
    let mut parts: Vec<&str> = squashed.split('+').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err("Say one key or combination, like \"Enter\" or \"Ctrl+S\".".into());
    }
    let key = parts.pop().unwrap_or("");
    let mut mods: Vec<&str> = Vec::new();
    for m in parts {
        let m = match m {
            "cmd" | "command" => "ctrl",
            "option" | "opt" => "alt",
            m => m,
        };
        if !mods.contains(&m) {
            mods.push(m);
        }
    }
    for m in &mods {
        if !["ctrl", "control", "shift", "alt"].contains(m) {
            return Err(if matches!(*m, "win" | "windows" | "meta") { "Bob never presses the Windows key.".to_string() } else { format!("Unknown key \"{m}\".") });
        }
    }
    let has = |m: &str| mods.contains(&m);
    let ctrl = has("ctrl") || has("control");
    if ctrl && has("alt") {
        return Err("Bob never presses Ctrl+Alt combinations.".into());
    }
    let named = match key {
        "enter" => Some("{ENTER}"),
        "tab" => Some("{TAB}"),
        "esc" | "escape" => Some("{ESC}"),
        "up" => Some("{UP}"),
        "down" => Some("{DOWN}"),
        "left" => Some("{LEFT}"),
        "right" => Some("{RIGHT}"),
        "home" => Some("{HOME}"),
        "end" => Some("{END}"),
        "pageup" => Some("{PGUP}"),
        "pagedown" => Some("{PGDN}"),
        "backspace" => Some("{BACKSPACE}"),
        "delete" | "del" => Some("{DELETE}"),
        "space" => Some(" "),
        "insert" => Some("{INSERT}"),
        _ => None,
    };
    let f_key = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n) && key == format!("f{n}"));
    let k = match (named, f_key) {
        (Some(k), _) => k.to_string(),
        (None, Some(n)) => format!("{{F{n}}}"),
        _ if key.len() == 1 && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) => key.to_string(),
        _ => return Err(format!("Bob doesn't press \"{key}\".")),
    };
    Ok(format!("{}{}{}{k}", if ctrl { "^" } else { "" }, if has("shift") { "+" } else { "" }, if has("alt") { "%" } else { "" }))
}

/// Programs whose windows are plain text: Markdown marks would show up as literal * and #.
pub const PLAIN_TEXT_APPS: &[&str] = &["notepad", "mousepad", "gedit", "gnome-text-editor", "xed", "pluma", "kwrite", "featherpad", "textedit"];

/// plainText: Markdown as plain text, for typing into a plain-text window.
pub fn plain_text(md: &str) -> String {
    use super::jsre::replace_js as r;
    let s = md.replace("\r\n", "\n");
    let s = r(r"^```[^\n]*\n?", "gm", &s, "");
    let s = r(r"^#{1,6}\s+", "gm", &s, "");
    let s = r(r"^(\s*)[*+]\s+", "gm", &s, "$1- ");
    let s = r(r"\*\*(.+?)\*\*|__(.+?)__", "g", &s, "$1$2");
    let s = r(r"(^|[^*\w])\*(?!\s)([^*\n]+?)\*(?!\w)", "g", &s, "$1$2");
    let s = r(r"(^|[^_\w])_(?!\s)([^_\n]+?)_(?!\w)", "g", &s, "$1$2");
    let s = r(r"`([^`\n]+)`", "g", &s, "$1");
    let s = r(r"!?\[([^\]]+)\]\(([^)\s]+)\)", "g", &s, "$1 ($2)");
    let s = r(r"^>\s?", "gm", &s, "");
    // JS reads the \1 inside the class as the character U+0001.
    r(r"^\s*([-*_])\s*\1\s*\1[\s\x01]*$", "gm", &s, "")
}

/// Typing more than this is slow and fragile: the model is pointed at writing a .txt file instead.
pub const LONG_TYPING: usize = 1500;

/// no-save.js saysNoSave: the words of the ask say not to save (or not to make a file).
pub fn says_no_save(text: &str) -> bool {
    const NO: &str = r"(?:do\s*n[o']?t|don[’']t|do not|never|no need to|without|not)";
    const FILE: &str = r"(?:(?:a|any|the|it|this|that|to a|as a|it to a|it as a)\s+)?(?:new\s+)?(?:files?|documents?|copy|copies|txt|\.txt)";
    let says = format!(r"\b{NO}\s+(?:(?:to|be|bother(?:ing)?\s+to)\s+)?(?:sav(?:e|ing|ed)\b(?!\s+(?:me|you|us|time|money|space|energy))|creat(?:e|ing)\s+{FILE}|mak(?:e|ing)\s+{FILE}|writ(?:e|ing)\s+(?:it\s+)?(?:to|in|into)\s+{FILE}|keep(?:ing)?\s+{FILE})|\bno\s+(?:need\s+for\s+(?:a\s+)?)?(?:files?|saving)\b|\bunsaved\b");
    super::jsre::test(&says, "i", &js::slice(&js::squash_space(text), 4000))
}

/// Loose title match: Notepad renames "Untitled - Notepad" to "*hello - Notepad" after the first typing.
fn tidy_title(t: &str) -> String {
    js::trim(&super::jsre::replace(r"^\*\s*", "", &t.to_lowercase(), "")).to_string()
}
/// A new blank page: in a plain-text app the Hand only types into one of these, or a page it typed itself.
const NEW_PAGE: &str = r"^(untitled|new document|sans titre|sin t[ií]tulo|sem t[ií]tulo|unbenannt|senza titolo|naamloos|bez tytu[łl]u|無題|无标题|제목 없음)(\s|-|$)";
/// ctrl+n / ctrl+t: a new blank tab.
const NEW_TAB_KEYS: &str = r"^\^[nt]$";

fn plain_app(w: &Value) -> bool {
    PLAIN_TEXT_APPS.contains(&proc_name(w).as_str())
}

// ---------------------------------------------------------------- the helper

/// The helper as the tools see it: one request with its answer, the events it sent by itself, and stop.
pub trait Helper: Send + Sync {
    /// One request ({"id","op",...data}); the whole answer when it says ok, else the helper's reason.
    fn request(&self, op: &str, data: Value, timeout: Duration, stop: &AtomicBool) -> Result<Value, String>;
    /// The events the helper sent since the last call ({"event":"stopped","why":...}, {"event":"closed"}).
    fn events(&self) -> Vec<Value>;
    /// Ends the helper (the red bar goes with it). True when one was running.
    fn stop(&self) -> bool;
}

/// A started helper process: its input, its output, and a way to end it.
pub struct Proc {
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub kill: Box<dyn FnMut() + Send>,
}

/// What to start: the program and its arguments, and the helper file to write out first.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub cmd: Vec<String>,
    pub file: PathBuf,
    pub body: &'static str,
}

/// Starts a helper process. `Real` starts the real program; unit tests pass a fake process.
pub trait Spawner: Send + Sync {
    fn spawn(&self, launch: &Launch) -> Result<Proc, String>;
}

/// The real helper programs.
pub struct RealSpawner;

impl Spawner for RealSpawner {
    fn spawn(&self, launch: &Launch) -> Result<Proc, String> {
        // The helper sits in the data folder, written fresh when it differs from the one built in.
        if std::fs::read_to_string(&launch.file).ok().as_deref() != Some(launch.body) {
            if let Some(dir) = launch.file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            std::fs::write(&launch.file, launch.body).map_err(|e| format!("couldn't write the helper: {e}"))?;
        }
        let Some((exe, args)) = launch.cmd.split_first() else { return Err("no program to start".into()) };
        let mut c = std::process::Command::new(exe);
        c.args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        crate::no_data_out::apply(&mut c);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, as Node's windowsHide
        }
        let mut child = c.spawn().map_err(|e| e.to_string())?;
        let stdin = child.stdin.take().ok_or("no input")?;
        let stdout = child.stdout.take().ok_or("no output")?;
        Ok(Proc {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            kill: Box::new(move || {
                let _ = child.kill();
                let _ = child.wait();
            }),
        })
    }
}

type Waiting = HashMap<String, mpsc::Sender<Result<Value, String>>>;

struct Running {
    stdin: Box<dyn Write + Send>,
    kill: Option<Box<dyn FnMut() + Send>>,
    waiting: Waiting,
    /// What the helper said it is missing before it stopped ({"event":"broken"}).
    broken: String,
    gen: u64,
}

#[derive(Default)]
struct DState {
    child: Option<Running>,
    events: Vec<Value>,
    used: Option<Instant>,
    launch: Option<Launch>,
    gen: u64,
    reaper: bool,
}

struct DInner {
    spawner: Arc<dyn Spawner>,
    idle: Duration,
    st: Mutex<DState>,
    ids: AtomicU64,
}

/// AppsDriver: starts the helper when a request needs it, matches answers to requests by id, keeps its events, and
/// stops it after `idle` unused.
pub struct Driver {
    inner: Arc<DInner>,
}

impl Driver {
    pub fn new(spawner: Arc<dyn Spawner>, idle: Duration) -> Driver {
        Driver { inner: Arc::new(DInner { spawner, idle, st: Mutex::new(DState::default()), ids: AtomicU64::new(0) }) }
    }

    /// The program the next start uses (the running helper is kept).
    pub fn set_launch(&self, launch: Launch) {
        self.inner.st.lock().unwrap().launch = Some(launch);
    }

    pub fn running(&self) -> bool {
        self.inner.st.lock().unwrap().child.is_some()
    }

    fn start(inner: &Arc<DInner>, st: &mut DState) -> Result<(), String> {
        if st.child.is_some() {
            return Ok(());
        }
        let Some(launch) = st.launch.clone() else { return Err("The apps helper didn't start: nothing to start.".into()) };
        let p = inner.spawner.spawn(&launch).map_err(|e| format!("The apps helper didn't start: {e}"))?;
        st.gen += 1;
        let gen = st.gen;
        st.child = Some(Running { stdin: p.stdin, kill: Some(p.kill), waiting: HashMap::new(), broken: String::new(), gen });
        let weak = Arc::downgrade(inner);
        let out = p.stdout;
        std::thread::spawn(move || read_helper(weak, gen, out));
        if !st.reaper {
            st.reaper = true;
            let weak = Arc::downgrade(inner);
            std::thread::spawn(move || reap(weak));
        }
        Ok(())
    }

    fn stop_inner(inner: &DInner) -> bool {
        let c = inner.st.lock().unwrap().child.take();
        let Some(mut c) = c else { return false };
        for (_, w) in c.waiting.drain() {
            let _ = w.send(Err("The apps helper stopped.".into()));
        }
        let _ = c.stdin.write_all(b"{\"id\":\"bye\",\"op\":\"quit\"}\n");
        let _ = c.stdin.flush();
        drop(c.stdin);
        if let Some(mut kill) = c.kill.take() {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1500));
                kill();
            });
        }
        true
    }
}

/// Reads the helper's lines: answers go to their request, events are kept, and its end rejects what still waits.
fn read_helper(weak: Weak<DInner>, gen: u64, out: Box<dyn Read + Send>) {
    let r = BufReader::new(out);
    for line in r.lines() {
        let Ok(line) = line else { break };
        let line = js::trim(&line).to_string();
        if line.is_empty() {
            continue;
        }
        let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(inner) = weak.upgrade() else { return };
        let mut st = inner.st.lock().unwrap();
        let Some(c) = st.child.as_mut().filter(|c| c.gen == gen) else { return };
        if m.get("event").is_some_and(|e| e == "broken") {
            let e = js::string_or_empty(m.get("error"));
            c.broken = if e.is_empty() { "The apps helper could not start.".into() } else { e };
            continue;
        }
        if js::truthy(m.get("event")) {
            st.events.push(m);
            continue;
        }
        let id = js::string(m.get("id"));
        if let Some(w) = c.waiting.remove(&id) {
            let _ = w.send(if m["ok"] == true {
                Ok(m)
            } else {
                let e = js::string_or_empty(m.get("error"));
                Err(if e.is_empty() { "The app did not answer.".into() } else { e })
            });
        }
    }
    let Some(inner) = weak.upgrade() else { return };
    let mut st = inner.st.lock().unwrap();
    if st.child.as_ref().is_some_and(|c| c.gen == gen) {
        let mut c = st.child.take().unwrap();
        let why = if c.broken.is_empty() { "The apps helper stopped.".to_string() } else { c.broken.clone() };
        for (_, w) in c.waiting.drain() {
            let _ = w.send(Err(why.clone()));
        }
        st.events.push(json!({ "event": "closed" }));
        drop(st);
        if let Some(mut kill) = c.kill.take() {
            kill();
        }
    }
}

/// Stops the helper once it has been unused for `idle`.
fn reap(weak: Weak<DInner>) {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Some(inner) = weak.upgrade() else { return };
        let old = {
            let st = inner.st.lock().unwrap();
            st.child.is_some() && st.used.is_some_and(|u| u.elapsed() >= inner.idle)
        };
        if old {
            Driver::stop_inner(&inner);
        }
    }
}

impl Helper for Driver {
    fn request(&self, op: &str, data: Value, timeout: Duration, stop: &AtomicBool) -> Result<Value, String> {
        let id = format!("{:08x}", self.inner.ids.fetch_add(1, Ordering::SeqCst) as u32 ^ 0x5bd1_e995);
        let (tx, rx) = mpsc::channel();
        {
            let mut st = self.inner.st.lock().unwrap();
            Driver::start(&self.inner, &mut st)?;
            st.used = Some(Instant::now());
            let mut msg = Map::new();
            msg.insert("id".into(), json!(id));
            msg.insert("op".into(), json!(op));
            for (k, v) in data.as_object().cloned().unwrap_or_default() {
                msg.insert(k, v);
            }
            let c = st.child.as_mut().expect("started");
            c.waiting.insert(id.clone(), tx);
            let line = format!("{}\n", Value::Object(msg));
            // A helper that is gone answers through its end (read_helper), with the reason it gave.
            let _ = c.stdin.write_all(line.as_bytes()).and_then(|()| c.stdin.flush());
        }
        let until = Instant::now() + timeout;
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(r) => return r,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("The apps helper stopped.".into()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stop.load(Ordering::SeqCst) {
                // The job was stopped: the helper (and its red bar) goes at once.
                Driver::stop_inner(&self.inner);
                return Err("Stopped.".into());
            }
            if Instant::now() >= until {
                if let Some(c) = self.inner.st.lock().unwrap().child.as_mut() {
                    c.waiting.remove(&id);
                }
                return Err("The app took too long to answer.".into());
            }
        }
    }

    fn events(&self) -> Vec<Value> {
        std::mem::take(&mut self.inner.st.lock().unwrap().events)
    }

    fn stop(&self) -> bool {
        Driver::stop_inner(&self.inner)
    }
}

/// appsHelperCommand: the helper for this computer, and the program that runs it. BOB_APPS_PYTHON picks the Python on
/// Linux (the distribution's own /usr/bin/python3 first: that is the one with PyGObject).
pub fn helper_launch(os: &str, m: &crate::Machine, dir: &Path, pid: u32, ppid: u32) -> Launch {
    let (pid, ppid) = (pid.to_string(), ppid.to_string());
    let s = |p: &Path| js::ps(p);
    match os {
        "mac" => {
            let file = dir.join("bob-apps-mac.js");
            Launch { cmd: vec!["/usr/bin/osascript".into(), "-l".into(), "JavaScript".into(), s(&file), pid, ppid], file, body: HELPER_MAC }
        }
        "linux" => {
            let file = dir.join("bob-apps-linux.py");
            let py = m.env("BOB_APPS_PYTHON").filter(|p| !p.is_empty()).map(str::to_string).unwrap_or_else(|| if (m.outside_exists)(Path::new("/usr/bin/python3")) { "/usr/bin/python3".into() } else { "python3".into() });
            Launch { cmd: vec![py, s(&file), "--bob-pid".into(), pid, "--bob-parent".into(), ppid], file, body: HELPER_LINUX }
        }
        _ => {
            let file = dir.join("bob-apps.ps1");
            let root = m.env("SystemRoot").filter(|p| !p.is_empty()).unwrap_or("C:\\Windows");
            let ps = format!("{root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
            let cmd = vec![ps, "-NoProfile".into(), "-NonInteractive".into(), "-ExecutionPolicy".into(), "Bypass".into(), "-STA".into(), "-File".into(), s(&file), "-BobPid".into(), pid, "-BobParent".into(), ppid];
            Launch { cmd, file, body: HELPER_WIN }
        }
    }
}

/// The words that differ by computer: where apps are listed, who refuses, what reads the buttons.
pub struct Words {
    pub menu: &'static str,
    pub system: &'static str,
    pub reader: &'static str,
    pub admin: &'static str,
}

pub fn words(os: &str) -> Words {
    match os {
        "mac" => Words { menu: "Applications folder", system: "macOS", reader: "macOS Accessibility", admin: "if it asks for your password, macOS asks you" },
        "linux" => Words { menu: "app menu", system: "the Linux desktop", reader: "AT-SPI (Linux accessibility)", admin: "if it asks for your password, the desktop asks you" },
        _ => Words { menu: "Start menu", system: "Windows", reader: "UI Automation", admin: "if it asks for admin, Windows asks you" },
    }
}

// ---------------------------------------------------------------- what the Hand keeps between calls

/// The Hand's memory between calls (Node's appsTools state), kept while the program runs.
#[derive(Default)]
pub struct State {
    /// Every title a window has had (by hwnd), so a window used before is found after it renames itself.
    seen: HashMap<String, BTreeSet<String>>,
    /// The titles of pages the Hand typed itself, by window.
    own: HashMap<String, BTreeSet<String>>,
    /// The job in which the user took back the mouse: the rest of it is refused this Hand.
    stopped_job: Option<String>,
    /// The job of the last action (the one a "stopped" event belongs to).
    last_job: Option<String>,
    /// A "stopped" not yet told to the chat: the job and how ("pressed Esc", "moved the mouse").
    told: Option<(String, String)>,
    driving: bool,
    /// Counts actions, so the 10-second "bar off" after an "Allow the rest" streak only ends the latest one.
    acts: u64,
}

/// What a check found, for its run (Node's ctx.appsOpen, appsWindow, appsTarget, appsKeys, appsExpect, appsText,
/// appsAt, appsOpenFirst).
#[derive(Debug, Clone, Default)]
pub struct Picked {
    open: Option<Value>,
    open_first: bool,
    window: Option<Value>,
    target: Option<Value>,
    keys: Option<String>,
    expect: Option<String>,
    text: Option<String>,
    at: Option<(i64, i64)>,
}

/// A check's card: its words and its own fields (command, cwd, button, hand), and what it found.
#[derive(Debug)]
pub struct Check {
    pub text: String,
    pub extra: Value,
    pub picked: Picked,
}

/// What an apps job needs: the settings, the computer's kind, the helper, the Hand's memory, Stop, the job, and the
/// clock.
pub struct Ax<'a> {
    pub cfg: &'a Value,
    pub os: &'static str,
    pub helper: Arc<dyn Helper>,
    pub state: Arc<Mutex<State>>,
    pub stop: &'a AtomicBool,
    pub job: &'a str,
    /// This program and the one that started it: their windows are never touched.
    pub own_pids: Vec<u32>,
    pub now: i64,
    /// The words of the ask (no-save.js reads them).
    pub turn_text: String,
    pub open_wait: Duration,
    pub open_tries: u32,
    /// The vision model, for a look by eye (eyes.rs; None where no chat can ask one).
    pub look: Option<super::eyes::Look<'a>>,
}

impl Ax<'_> {
    fn who(&self) -> String {
        super::who(self.cfg)
    }
    fn log(&self, text: &str) {
        crate::logbook::log(self.cfg, "hands", text);
    }
    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    fn ask(&self, op: &str, data: Value) -> Result<Value, String> {
        let r = self.helper.request(op, data, ANSWER_WITHIN, self.stop);
        self.drain();
        r
    }
    /// The helper's own events (Node's onEvent): the user took back control, or the helper ended.
    fn drain(&self) {
        for m in self.helper.events() {
            let mut st = self.st();
            match m.get("event").and_then(Value::as_str) {
                Some("stopped") => {
                    st.driving = false;
                    let why = if m["why"] == "esc" { "pressed Esc" } else { "moved the mouse" };
                    if let Some(job) = st.last_job.clone() {
                        st.stopped_job = Some(job.clone());
                        st.told = Some((job, why.to_string()));
                    }
                    drop(st);
                    self.log(&format!("apps: {} {why}; Bob stopped driving", self.who()));
                }
                Some("closed") => st.driving = false,
                _ => {}
            }
        }
    }
    fn words(&self) -> Words {
        words(self.os)
    }
}

/// The Hand switched off: the helper stops, and the call is refused with the reason.
fn off(ax: &Ax) -> Result<(), String> {
    if hands::hand_on(ax.cfg, "apps", ax.os) {
        return Ok(());
    }
    ax.helper.stop();
    Err(hands::hand_off_why(ax.cfg, "apps", ax.os))
}

fn not_stopped(ax: &Ax) -> Result<(), String> {
    ax.drain();
    if ax.st().stopped_job.as_deref() == Some(ax.job) {
        let who = ax.cfg.get("userName").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "The user".into());
        return Err(format!("{who} took back the mouse, so Bob stopped using apps for this job. Don't try again; ask what they'd like instead."));
    }
    Ok(())
}

/// `${v}` as a template literal writes it.
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(v) => js::string(Some(v)),
    }
}

fn hwnd(w: &Value) -> String {
    tpl(w.get("hwnd"))
}

fn title(w: &Value) -> String {
    tpl(w.get("title"))
}

fn label(w: &Value) -> String {
    format!("{} ({})", title(w), tpl(w.get("process")))
}

fn remember(ax: &Ax, w: &Value) {
    ax.st().seen.entry(hwnd(w)).or_default().insert(tidy_title(&title(w)));
}

fn own_page(ax: &Ax, w: &Value) -> bool {
    !plain_app(w) || super::jsre::test(NEW_PAGE, "i", &tidy_title(&title(w))) || ax.st().own.get(&hwnd(w)).is_some_and(|t| t.contains(&tidy_title(&title(w))))
}

fn not_theirs(ax: &Ax, w: &Value) -> String {
    let p = tpl(w.get("process"));
    let shown = super::jsre::replace(r"^\*\s*", "", &super::jsre::replace(r"\s*-\s*[^-]*$", "", &title(w), ""), "");
    format!(
        "That {} window is showing \"{shown}\", a page that was already open (maybe an unsaved note of {}'s), so Bob won't type into it. For a new blank page: app_act keys \"ctrl+n\" in that window, then type there. Don't touch the old page.",
        if p == "notepad" { "Notepad" } else { &p },
        ax.who()
    )
}

/// The open windows the helper can see (those with a title).
fn windows(ax: &Ax) -> Result<Vec<Value>, String> {
    let r = ax.ask("windows", json!({}))?;
    Ok(r["windows"].as_array().cloned().unwrap_or_default().into_iter().filter(|w| js::truthy(Some(w)) && js::truthy(w.get("title"))).collect())
}

/// findWindow: "window" may be the number from a list, part of a title, or a program name.
fn find_window(ax: &Ax, want: Option<&Value>) -> Result<Value, String> {
    let list = windows(ax)?;
    let s = js::trim(&js::string_or_empty(want)).to_lowercase();
    if s.is_empty() {
        return Err("Say which window.".into());
    }
    let low = |w: &Value| title(w).to_lowercase();
    let procl = |w: &Value| tpl(w.get("process")).to_lowercase();
    let hits: Vec<Value> = list.iter().filter(|w| hwnd(w) == s).cloned().collect();
    let mut by_title: Vec<Value> = if !hits.is_empty() {
        hits
    } else {
        let bare = super::jsre::replace(r"\.exe$", "", &s, "");
        list.iter().filter(|w| low(w) == s || low(w).contains(&s) || tidy_title(&title(w)) == tidy_title(&s) || procl(w) == bare).cloned().collect()
    };
    if by_title.is_empty() {
        let st = ax.st();
        by_title = list.iter().filter(|w| st.seen.get(&hwnd(w)).is_some_and(|t| t.contains(&tidy_title(&s)))).cloned().collect();
    }
    if by_title.is_empty() {
        let words: Vec<String> = s.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '+')).filter(|x| js::len16(x) > 2).map(str::to_string).collect();
        let mut procs: Vec<String> = Vec::new();
        for w in &list {
            let p = procl(w);
            if words.contains(&p) && !procs.contains(&p) {
                procs.push(p);
            }
        }
        if procs.len() == 1 {
            let same: Vec<Value> = list.iter().filter(|w| procl(w) == procs[0]).cloned().collect();
            if same.len() == 1 {
                by_title = same;
            }
        }
    }
    if by_title.is_empty() {
        let open: Vec<String> = list.iter().filter(|w| blocked_window(Some(w), &ax.own_pids).is_empty()).take(15).map(label).collect();
        let open = if open.is_empty() { "none".to_string() } else { open.join("; ") };
        return Err(format!("No open window matches \"{}\". Open ones: {open}.", tpl(want)));
    }
    let Some(w) = by_title.iter().find(|w| blocked_window(Some(w), &ax.own_pids).is_empty()).cloned() else {
        return Err(blocked_window(by_title.first(), &ax.own_pids));
    };
    remember(ax, &w);
    Ok(w)
}

fn target_text(t: &Value) -> String {
    let nth = js::number(t.get("nth"));
    let parts = [
        js::string_or_empty(t.get("type")),
        if js::truthy(t.get("name")) { format!("\"{}\"", js::string(t.get("name"))) } else { String::new() },
        if js::truthy(t.get("id")) { format!("[id {}]", js::string(t.get("id"))) } else { String::new() },
        if nth > 1.0 { format!("#{}", js::num_text(nth)) } else { String::new() },
    ];
    let s = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        "the window".into()
    } else {
        s
    }
}

/// For the card: no "[id 15]" bits.
fn plain(l: &str) -> String {
    js::trim(&super::jsre::replace(r"\s*\[id [^\]]*\]", "g", l, "")).to_string()
}

/// A field by its name alone ('Document "Text editor"' -> 'Text editor').
fn field(l: &str) -> String {
    let p = plain(l);
    match super::jsre::first(r#""([^"]+)""#, "", &p) {
        Some(g) => g.get(1).cloned().flatten().map(|(_, s)| s).unwrap_or(p),
        None => p,
    }
}

/// eyes.js eyesWhy, in Lightsmith's words: why a look by eye can't happen ('' when a vision model would be asked).
pub fn eyes_why(cfg: &Value) -> String {
    if js::trim(&js::string_or_empty(js::at(cfg, &["models", "eyes"]))).is_empty() {
        return format!("no model is picked for \"Seeing pictures\" (Settings, Models), so the result can't be checked by looking; {} can pick a vision model there", super::who(cfg));
    }
    if hands::settings(cfg)["eyesCheck"] == false {
        return "\"Visual check\" is off in Settings, Hands".into();
    }
    String::new()
}

/// A look by eye at window `w` (eyes.js eyesCheck): its picture goes to the vision model, not to the chat.
fn eyes_line(ax: &Ax, w: &Value, file: Option<&Path>, expect: &str, ask: &str) -> String {
    let why = eyes_why(ax.cfg);
    let taken;
    let file = match file {
        Some(f) => Some(f),
        None if why.is_empty() => {
            taken = picture(ax, w).ok().map(|(f, _)| f);
            taken.as_deref()
        }
        None => None,
    };
    super::eyes::check(ax.cfg, &why, ax.look, file, expect, ask)
}

/// A picture of the window, saved beside the pictures (painterDir, else the data folder); its file and the chat event.
fn picture(ax: &Ax, w: &Value) -> Result<(PathBuf, Value), String> {
    let name = format!("window-{}.png", ax.now);
    let dir = js::string_or_empty(ax.cfg.get("painterDir"));
    let dir = if dir.is_empty() { js::string_or_empty(ax.cfg.get("dataDir")) } else { dir };
    let file = Path::new(&dir).join(&name);
    ax.ask("picture", json!({ "hwnd": w.get("hwnd").cloned().unwrap_or(Value::Null), "file": js::ps(&file) }))?;
    let ev = json!({ "type": "image", "url": format!("/images/{}", crate::files::encode_uri_component(&name)), "file": js::ps(&file) });
    Ok((file, ev))
}

fn card(text: String, command: String, cwd: String, button: &str, picked: Picked) -> Check {
    Check { text, extra: json!({ "command": command, "cwd": cwd, "button": button, "hand": true }), picked }
}

fn num_value(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        json!(f as i64)
    } else {
        json!(f)
    }
}

// ---------------------------------------------------------------- open_app

pub fn open_check(ax: &Ax, args: &Value) -> Result<Check, String> {
    off(ax)?;
    not_stopped(ax)?;
    let want = js::trim(&js::string_or_empty(args.get("name"))).to_string();
    if want.is_empty() {
        return Err("Say which app.".into());
    }
    let b = blocked_app(&want);
    if !b.is_empty() {
        return Err(b);
    }
    let r = ax.ask("apps", json!({}))?;
    let apps: Vec<Value> = r["apps"].as_array().cloned().unwrap_or_default().into_iter().filter(|a| js::truthy(Some(a)) && js::truthy(a.get("name")) && js::truthy(a.get("appId")) && blocked_app(&js::string(a.get("name"))).is_empty()).collect();
    let lw = want.to_lowercase();
    let name = |a: &Value| js::string(a.get("name")).to_lowercase();
    let hit = apps.iter().find(|a| name(a) == lw).or_else(|| apps.iter().find(|a| name(a).starts_with(&lw))).or_else(|| apps.iter().find(|a| name(a).contains(&lw)));
    let wd = ax.words();
    let Some(hit) = hit else { return Err(format!("No {} app called \"{want}\".", wd.menu)) };
    let n = js::string(hit.get("name"));
    let picked = Picked { open: Some(hit.clone()), ..Default::default() };
    Ok(card(format!("Open {n} (as you, not as administrator; {}).", wd.admin), format!("Open {n}"), format!("the {}", wd.menu), "Open it", picked))
}

pub fn open_run(ax: &Ax, picked: &mut Picked) -> Result<String, String> {
    off(ax)?;
    not_stopped(ax)?;
    let Some(hit) = picked.open.take() else { return Err("Nothing to open.".into()) };
    let n = js::string(hit.get("name"));
    let wd = ax.words();
    let who = ax.who();
    let before: BTreeSet<String> = windows(ax)?.iter().map(hwnd).collect();
    if let Err(e) = ax.ask("open", json!({ "appId": hit.get("appId").cloned().unwrap_or(Value::Null) })) {
        ax.log(&format!("apps: open {n} failed: {e}"));
        return Err(format!("{n} did not open: {e} (That is the real reason, from {}. Tell {who} it plainly; don't say it opened.)", wd.system));
    }
    // Only say it opened once a new window is really there.
    for _ in 0..ax.open_tries {
        std::thread::sleep(ax.open_wait);
        if ax.stop.load(Ordering::SeqCst) {
            return Err("Stopped.".into());
        }
        let fresh: Vec<Value> = windows(ax)?.into_iter().filter(|w| !before.contains(&hwnd(w))).collect();
        let Some(mut w) = fresh.into_iter().next() else { continue };
        remember(ax, &w);
        ax.log(&format!("apps: opened {n} ({})", label(&w)));
        // Notepad came back on an old page (last time's tabs): a new blank tab, so nothing of yours is typed over.
        if plain_app(&w) && !own_page(ax, &w) {
            let old = title(&w);
            let tab = ax.ask("drive", json!({ "on": true })).and_then(|_| {
                ax.ask("act", json!({ "hwnd": w.get("hwnd").cloned().unwrap_or(Value::Null), "action": "keys", "target": {}, "text": "", "keys": "^n", "expect": "", "allowPassword": false }))
            });
            if let Err(e) = tab {
                ax.log(&format!("apps: a new blank tab in {n} failed: {e}"));
            }
            let _ = ax.ask("drive", json!({ "on": false }));
            std::thread::sleep(ax.open_wait);
            let id = hwnd(&w);
            if let Some(x) = windows(ax)?.into_iter().find(|x| hwnd(x) == id) {
                w = x;
            }
            remember(ax, &w);
            if !own_page(ax, &w) {
                return Ok(format!("{n} opened, but on a page that was already there (\"{old}\"), and a new blank tab didn't come. Don't type into it: tell {who}, and ask them to open a new tab (ctrl+n) or close the old one first."));
            }
            ax.log(&format!("apps: {n} came back on an old page, so Bob opened a new blank tab"));
            return Ok(format!("Opened {n}. It came back on a page that was already there, so Bob opened a new blank tab (\"{}\") and left the old one alone. Use app_look on it before clicking or typing.", title(&w)));
        }
        return Ok(format!("Opened {n}: its window \"{}\" is open. Use app_look on it before clicking or typing.", title(&w)));
    }
    ax.log(&format!("apps: asked {} to open {n}, but no new window appeared", wd.system));
    let secs = (f64::from(ax.open_tries) * ax.open_wait.as_millis() as f64 / 1000.0).round();
    Ok(format!(
        "{} was asked to open {n}, but no new window appeared within {} seconds. It may still be starting: check the taskbar, or ask Bob to try again. Do not say it opened. Tell {who} that, and offer to try again or check with app_look (it may have opened behind, or reused a window that was already open).",
        if wd.system == "the Linux desktop" { "The Linux desktop" } else { wd.system },
        js::num_text(secs)
    ))
}

// ---------------------------------------------------------------- app_look

pub fn look_check(ax: &Ax, args: &Value) -> Result<Check, String> {
    off(ax)?;
    not_stopped(ax)?;
    if !js::truthy(args.get("window")) {
        return Ok(card("See which windows are open (just their titles).".into(), "List open windows".into(), "your desktop".into(), "Allow", Picked::default()));
    }
    // Asked to open an app, small models call app_look on it: app_look on an app that isn't open opens it first
    // (open_app's own rules and card), then looks.
    let w = match find_window(ax, args.get("window")) {
        Ok(w) => w,
        Err(e) => {
            let Ok(mut opened) = open_check(ax, &json!({ "name": args.get("window").cloned().unwrap_or(Value::Null) })) else { return Err(e) };
            opened.picked.open_first = true;
            opened.text = format!("{} Then look at its window: read the names of its buttons, fields and menus. Password fields are never read.", opened.text);
            opened.extra["command"] = json!(format!("{}, then look at it", js::string(opened.extra.get("command"))));
            return Ok(opened);
        }
    };
    let pic = js::truthy(args.get("picture")) || js::truthy(args.get("ask"));
    let ask = if js::truthy(args.get("ask")) { format!(" so a vision model can answer: \"{}\"", js::slice(&js::string(args.get("ask")), 120)) } else { String::new() };
    let text = format!("Look at {}: read the names of its buttons, fields and menus{}{ask}. Password fields are never read.", label(&w), if pic { ", and take a picture of it" } else { "" });
    let (command, cwd) = (format!("Look at {}", title(&w)), tpl(w.get("process")));
    Ok(card(text, command, cwd, "Allow", Picked { window: Some(w), ..Default::default() }))
}

pub fn look_run(ax: &Ax, args: &Value, picked: &mut Picked, events: &mut Vec<Value>) -> Result<String, String> {
    off(ax)?;
    not_stopped(ax)?;
    let wd = ax.words();
    if !js::truthy(args.get("window")) {
        let list: Vec<Value> = windows(ax)?.into_iter().filter(|w| blocked_window(Some(w), &ax.own_pids).is_empty()).collect();
        ax.log(&format!("apps: listed {} windows", list.len()));
        if list.is_empty() {
            return Ok("No windows Bob may use are open.".into());
        }
        return Ok(format!("Open windows:\n{}", list.iter().take(40).map(|w| format!("- {}", label(w))).collect::<Vec<_>>().join("\n")));
    }
    let mut opened = String::new();
    if picked.open_first {
        picked.open_first = false;
        let r = open_run(ax, picked)?;
        if !r.starts_with("Opened ") {
            return Ok(r);
        }
        opened = "(It wasn't open, so Bob opened it first.)\n".into();
    }
    let w = match picked.window.take() {
        Some(w) => w,
        None => find_window(ax, args.get("window"))?,
    };
    let r = ax.ask("look", json!({ "hwnd": w.get("hwnd").cloned().unwrap_or(Value::Null), "max": 150 }))?;
    // Linux text areas often have no name.
    let all: Vec<Value> = r["items"].as_array().cloned().unwrap_or_default().into_iter().filter(|x| js::truthy(Some(x)) && (js::truthy(x.get("name")) || js::truthy(x.get("id")) || x["type"] == "Edit" || js::truthy(x.get("typable")))).collect();
    let typable = |x: &Value| js::truthy(x.get("typable")) && !js::truthy(x.get("password"));
    // Where it can type comes first, so a small model doesn't aim at a label (Notepad's "ContentTextBlock").
    let items: Vec<&Value> = all.iter().filter(|x| typable(x)).chain(all.iter().filter(|x| !typable(x))).collect();
    let type_here: Vec<&&Value> = items.iter().filter(|x| typable(x)).collect();
    ax.log(&format!("apps: looked at {} ({} things)", label(&w), items.len()));
    let mut pic = String::new();
    let wants_pic = js::truthy(args.get("picture"));
    if wants_pic || js::truthy(args.get("ask")) {
        let (file, ev) = picture(ax, &w)?;
        if wants_pic {
            if js::exists(&file) {
                events.push(ev);
            }
            pic.push_str("\nA picture of the window is in the chat.");
        }
        if js::truthy(args.get("ask")) {
            pic.push('\n');
            pic.push_str(&eyes_line(ax, &w, Some(&file), "", &js::string(args.get("ask"))));
        }
    }
    if items.is_empty() && !js::truthy(args.get("ask")) {
        pic.push_str(&format!("\nNothing readable here: this app doesn't name its buttons for {}. To work in it, call app_look again with ask (a question about what the window shows; a vision model answers from a picture), then app_act with action click_at and x, y in that picture's pixels.", wd.reader));
    }
    let lines: Vec<String> = items
        .iter()
        .take(150)
        .map(|x| {
            let name = if js::truthy(x.get("name")) { format!(" \"{}\"", js::slice(&js::string(x.get("name")), 80)) } else { String::new() };
            let id = if js::truthy(x.get("id")) { format!(" [id {}]", js::slice(&js::string(x.get("id")), 40)) } else { String::new() };
            let kind = if js::truthy(x.get("password")) {
                " (password field: never typed in)"
            } else if js::truthy(x.get("typable")) {
                " (you can type here)"
            } else {
                ""
            };
            let grey = if x["enabled"] == false { " (greyed out)" } else { "" };
            let value = if js::truthy(x.get("value")) { format!(" = \"{}\"", js::slice(&js::string(x.get("value")), 60)) } else { String::new() };
            format!("- {}{name}{id}{kind}{grey}{value}", tpl(x.get("type")))
        })
        .collect();
    let head = if type_here.is_empty() {
        "Nothing in this window takes typing.\n".to_string()
    } else {
        let names: Vec<String> = type_here
            .iter()
            .take(5)
            .map(|x| {
                let n = if js::truthy(x.get("name")) { x.get("name") } else { x.get("id") };
                format!("{}{}", tpl(x.get("type")), if js::truthy(n) { format!(" \"{}\"", js::slice(&js::string(n), 60)) } else { String::new() })
            })
            .collect();
        format!("You can type in: {}. Anything else is for clicking or reading.\n", names.join("; "))
    };
    let body = if lines.is_empty() { format!("(nothing readable; this app may not support {})", wd.reader) } else { lines.join("\n") };
    Ok(format!("{opened}Window: {}\n{head}{body}{pic}\nTo use one, call app_act with its type and name (and id if names repeat). To type, pick one marked \"you can type here\".", label(&w)))
}

// ---------------------------------------------------------------- app_act

const PASSWORDS_ON: &str = "Bob never types into password fields (\"Never type into password fields\" is on in Settings, Hands).";

pub fn act_check(ax: &Ax, args: &Value) -> Result<Check, String> {
    off(ax)?;
    not_stopped(ax)?;
    let w = find_window(ax, args.get("window"))?;
    let action = js::string_or_empty(args.get("action"));
    let s200 = |k: &str| if js::truthy(args.get(k)) { js::slice(&js::string(args.get(k)), 200) } else { String::new() };
    let nth = js::number(args.get("nth"));
    let nth = if nth.is_nan() || nth == 0.0 { 1.0 } else { nth }.clamp(1.0, 50.0);
    let kind = if js::truthy(args.get("type")) { js::string(args.get("type")).chars().filter(char::is_ascii_alphabetic).collect() } else { String::new() };
    let target = json!({ "type": kind, "name": s200("name"), "id": s200("id"), "nth": num_value(nth) });
    let (t_name, t_id) = (js::string(target.get("name")), js::string(target.get("id")));
    let mut picked = Picked::default();
    if action == "click_at" {
        let (x, y) = (js::number(args.get("x")), js::number(args.get("y")));
        let whole = |v: f64| v.is_finite() && v.fract() == 0.0 && (0.0..=20000.0).contains(&v);
        if !whole(x) || !whole(y) {
            return Err("click_at needs x and y: whole numbers of pixels from the top-left of the window picture (take one with app_look, picture or ask).".into());
        }
        let sent = send_out_block(ax.cfg, Some(&w), "click_at", "", "");
        if !sent.is_empty() {
            return Err(sent);
        }
        let (x, y) = (x as i64, y as i64);
        picked.window = Some(w.clone());
        picked.at = Some((x, y));
        return Ok(card(format!("Click at {x}, {y} (pixels from the top-left of the window picture) in {}. {RED_BAR}", label(&w)), format!("Click at {x}, {y}"), label(&w), "Do it", picked));
    }
    // Ask the helper what this would really land on, so the card shows that (not just what the model named).
    let (mut real, mut note) = (String::new(), String::new());
    if ["type", "focus"].contains(&action.as_str()) || !t_name.is_empty() || !t_id.is_empty() {
        if !["click", "type", "keys", "focus"].contains(&action.as_str()) {
            return Err("The action should be click, type, keys, focus or click_at.".into());
        }
        let r = ax.ask("resolve", json!({ "hwnd": w.get("hwnd").cloned().unwrap_or(Value::Null), "action": action, "target": target }))?;
        if js::truthy(r.get("password")) && hands::limit_on(ax.cfg, "passwords") {
            return Err(PASSWORDS_ON.into());
        }
        if r["enabled"] == false {
            return Err(format!("{} is greyed out.", tpl(r.get("label"))));
        }
        real = js::string_or_empty(r.get("label"));
        if js::truthy(r.get("swapped")) {
            note = format!(" ({} doesn't accept typing, so Bob will type into the window's main text area instead)", plain(&js::string(r.get("swapped"))));
        }
    }
    let typing = action == "type" || (action == "keys" && !super::jsre::test(NEW_TAB_KEYS, "i", &keys_for(&js::string_or_empty(args.get("keys")))?));
    if typing && !own_page(ax, &w) {
        return Err(not_theirs(ax, &w));
    }
    let sent = send_out_block(ax.cfg, Some(&w), &action, &format!("{t_name} {real}"), &t_id);
    if !sent.is_empty() {
        return Err(sent);
    }
    let tt = || plain(&if real.is_empty() { target_text(&target) } else { real.clone() });
    let what = match action.as_str() {
        "click" => {
            if t_name.is_empty() && t_id.is_empty() {
                return Err("Say what to click (its name or id from app_look).".into());
            }
            format!("Click {}", tt())
        }
        "type" => {
            let given = args.get("text").filter(|v| !v.is_null());
            if given.is_none() || js::len16(&js::string(given)) > 4000 {
                return Err("Say the text to type (at most 4000 characters).".into());
            }
            if hands::limit_on(ax.cfg, "passwords") && super::jsre::test(r"password|passwd|pwd|\bpin\b", "i", &format!("{t_name} {t_id}")) {
                return Err(PASSWORDS_ON.into());
            }
            let mut text = js::string(given);
            // Plain-text windows get plain text: no literal ** and # marks.
            if plain_app(&w) {
                text = plain_text(&text);
            }
            let n = js::len16(&text);
            if n > LONG_TYPING {
                let mins = (n as f64 / 100.0 / 60.0).ceil().max(1.0) as u64;
                let who = ax.who();
                let then = if says_no_save(&ax.turn_text) {
                    format!("{who} said not to save a file, so don't offer one: type it in parts of up to {LONG_TYPING} characters (one card each), or ask {who} whether a shorter version will do.")
                } else {
                    format!("Offer {who} to save it as a .txt file instead (one approval) and open it in Notepad, then say where it is. (For you: use write_file. Never name tools like write_file to {who}.)")
                };
                return Err(format!("That's {n} characters, too long to type key by key (it would take about {mins} minute{}). {then}", if mins == 1 { "" } else { "s" }));
            }
            let said = format!("{}{}", js::slice(&text, 300), if n > 300 { "..." } else { "" });
            let at = field(&if real.is_empty() { target_text(&target) } else { real.clone() });
            picked.text = Some(text);
            // A one-line field gets the text in place of what is there; a document gets it added at the end.
            if super::jsre::test(r"^Edit\b", "", &real) {
                format!("Replace what's in \"{at}\" with: \"{said}\"")
            } else {
                format!("Add to the end of \"{at}\"{note}: \"{said}\"")
            }
        }
        "keys" => {
            let k = keys_for(&js::string_or_empty(args.get("keys")))?;
            let shown = format!(
                "Press {}{}{}",
                tpl(args.get("keys")),
                if !t_name.is_empty() || !t_id.is_empty() { format!(" in {}", tt()) } else { String::new() },
                if k.ends_with("%{F4}") { " (this closes the window)" } else { "" }
            );
            picked.keys = Some(k);
            shown
        }
        "focus" => format!("Put the cursor in {}{note}", tt()),
        _ => return Err("The action should be click, type, keys, focus or click_at.".into()),
    };
    picked.window = Some(w.clone());
    picked.target = Some(target);
    picked.expect = Some(real);
    Ok(card(format!("{what} in {}. {RED_BAR}", label(&w)), what, label(&w), "Do it", picked))
}

/// app_act's run. `streak`: "Allow the rest of this job" covers this window, so the red bar stays up between actions
/// (until 10 seconds after the last one).
pub fn act_run(ax: &Ax, args: &Value, picked: &mut Picked, streak: bool) -> Result<String, String> {
    off(ax)?;
    not_stopped(ax)?;
    let action = js::string_or_empty(args.get("action"));
    let w = match picked.window.take() {
        Some(w) => w,
        None => find_window(ax, args.get("window"))?,
    };
    let or_empty = |k: &str| js::string_or_empty(args.get(k));
    let target = picked.target.take().unwrap_or_else(|| {
        let n = js::number(args.get("nth"));
        json!({ "type": or_empty("type"), "name": or_empty("name"), "id": or_empty("id"), "nth": num_value(if n.is_nan() || n == 0.0 { 1.0 } else { n }) })
    });
    let keys = if action == "keys" {
        match picked.keys.take() {
            Some(k) => k,
            None => keys_for(&or_empty("keys"))?,
        }
    } else {
        String::new()
    };
    // What the card showed: if the window now resolves to something else, the helper does nothing.
    let expect = picked.expect.take().unwrap_or_default();
    let typed = picked.text.take().unwrap_or_else(|| match args.get("text") {
        None | Some(Value::Null) => String::new(),
        v => js::string(v),
    });
    let at = if action == "click_at" { Some(picked.at.take().map(|(x, y)| (x as f64, y as f64)).unwrap_or_else(|| (js::number(args.get("x")), js::number(args.get("y"))))) } else { None };
    if ["click", "type", "focus"].contains(&action.as_str()) && expect.is_empty() {
        return Err("Bob had no approved target for that action, so he did nothing. Ask again.".into());
    }
    if at.is_some_and(|(x, y)| !(x.is_finite() && x.fract() == 0.0 && y.is_finite() && y.fract() == 0.0)) {
        return Err("Bob had no approved place to click, so he did nothing. Ask again.".into());
    }
    ax.st().last_job = Some(ax.job.to_string());
    // Check the window again right before acting: it may have changed title (a password prompt) or closed.
    let id = hwnd(&w);
    let now = windows(ax)?.into_iter().find(|x| hwnd(x) == id);
    let b = blocked_window(now.as_ref(), &ax.own_pids);
    if !b.is_empty() {
        return Err(b);
    }
    let typing = action == "type" || (action == "keys" && !super::jsre::test(NEW_TAB_KEYS, "i", &keys));
    if let Some(now) = now.as_ref().filter(|n| typing && !own_page(ax, n)) {
        return Err(format!("{} (The page changed since the card. Nothing was typed.)", not_theirs(ax, now)));
    }
    let wd = ax.words();
    let who = ax.who();
    ax.ask("drive", json!({ "on": true }))?;
    let act_no = {
        let mut st = ax.st();
        st.driving = true;
        st.acts += 1;
        st.acts
    };
    let hw = w.get("hwnd").cloned().unwrap_or(Value::Null);
    let r = (|| {
        let sent = send_out_block(ax.cfg, now.as_ref(), &action, &format!("{} {expect}", js::string(target.get("name"))), &js::string(target.get("id")));
        if !sent.is_empty() {
            return Err(sent);
        }
        match at {
            Some((x, y)) => ax.ask("clickat", json!({ "hwnd": hw, "x": x as i64, "y": y as i64 })),
            None => ax.ask("act", json!({ "hwnd": hw, "action": action, "target": target, "text": if action == "type" { typed.clone() } else { String::new() }, "keys": keys, "expect": expect, "allowPassword": !hands::limit_on(ax.cfg, "passwords") })),
        }
    })();
    // With a card per action the mouse is the user's again between actions (it is needed for the next card); only an
    // "Allow the rest of this job" streak keeps the red bar up, until 10 seconds after the last action.
    let driving = ax.st().driving;
    if driving && !streak {
        ax.st().driving = false;
        let _ = ax.ask("drive", json!({ "on": false }));
    } else if driving {
        let (helper, state) = (ax.helper.clone(), ax.state.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            let mut st = state.lock().unwrap();
            if st.driving && st.acts == act_no {
                st.driving = false;
                drop(st);
                let _ = helper.request("drive", json!({ "on": false }), ANSWER_WITHIN, &AtomicBool::new(false));
            }
        });
    }
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            // The system's own reason, word for word, so the model passes it on instead of inventing one.
            ax.log(&format!("apps: {action} in {} failed: {e}", label(&w)));
            return Err(format!("{e} (That is the real reason, from {}. Tell {who} it in plain words; don't blame a \"simulation\" or guess another cause. Nothing else was done.)", wd.system));
        }
    };
    let did = js::string_or_empty(r.get("did"));
    let place = match at {
        Some((x, y)) => format!("at {}, {}", js::num_text(x), js::num_text(y)),
        None => target_text(&target),
    };
    ax.log(&format!("apps: {action} {place} in {}: {}", label(&w), if did.is_empty() { "done" } else { &did }));
    if action == "type" && plain_app(&w) {
        // The page's new name ("*Shopping list - Notepad") is the Hand's own page.
        if let Some(after) = windows(ax).unwrap_or_default().into_iter().find(|x| hwnd(x) == id) {
            ax.st().own.entry(id.clone()).or_default().insert(tidy_title(&title(&after)));
            remember(ax, &after);
        }
    }
    let eyes = if js::truthy(args.get("expect")) { format!("\n{}", eyes_line(ax, &w, None, &js::string(args.get("expect")), "")) } else { String::new() };
    if super::jsre::test("wasn't there", "", &did) {
        return Ok(format!("Not sure it worked: {did}. Have a look at the window to check. (Bob: say so plainly and use app_look before trying again.){eyes}"));
    }
    Ok(format!("Done: {}. Use app_look to check the result if it matters.{eyes}", if did.is_empty() { tpl(args.get("action")) } else { did }))
}

// ---------------------------------------------------------------- the three tools for the chat

/// approvalGroup: "Allow the rest of this job" covers the same app (open), the same window (look, act).
pub fn approval_group(name: &str, args: &Value) -> String {
    match name {
        "open_app" => format!("apps-open:{}", js::string_or_empty(args.get("name")).to_lowercase()),
        "app_look" => format!("apps-look:{}", if js::truthy(args.get("window")) { js::string(args.get("window")) } else { "*".into() }.to_lowercase()),
        _ => format!("apps-act:{}", js::string_or_empty(args.get("window")).to_lowercase()),
    }
}

/// The tools' lines in the chat.
pub fn summary(name: &str, args: &Value) -> String {
    let a = |k: &str| args.get(k);
    match name {
        "open_app" => format!("apps: open {}", tpl(a("name"))),
        "app_look" => format!("apps: look {}", if js::truthy(a("window")) { js::string(a("window")) } else { "(windows)".into() }),
        _ => {
            let action = tpl(a("action"));
            let n = if js::truthy(a("name")) { format!(" \"{}\"", js::string(a("name"))) } else { String::new() };
            let xy = if action == "click_at" { format!(" {}, {}", tpl(a("x")), tpl(a("y"))) } else { String::new() };
            format!("apps: {action}{n}{xy} in {}", tpl(a("window")))
        }
    }
}

pub fn check_with(ax: &Ax, name: &str, args: &Value) -> Result<Check, String> {
    match name {
        "open_app" => open_check(ax, args),
        "app_look" => look_check(ax, args),
        _ => act_check(ax, args),
    }
}

/// A tool's run: its result, and the events for the chat (a picture of the window).
pub fn run_with(ax: &Ax, name: &str, args: &Value, picked: Option<Picked>, streak: bool) -> Result<(String, Vec<Value>), String> {
    let mut picked = picked.unwrap_or_default();
    let mut events = Vec::new();
    let r = match name {
        "open_app" => open_run(ax, &mut picked),
        "app_look" => look_run(ax, args, &mut picked, &mut events),
        _ => act_run(ax, args, &mut picked, streak),
    };
    r.map(|t| (t, events))
}

/// The helper and the Hand's memory, kept while the program runs.
fn real() -> &'static (Arc<Driver>, Arc<Mutex<State>>) {
    static R: OnceLock<(Arc<Driver>, Arc<Mutex<State>>)> = OnceLock::new();
    R.get_or_init(|| (Arc::new(Driver::new(Arc::new(RealSpawner), IDLE)), Arc::new(Mutex::new(State::default()))))
}

/// Stops the real helper (and its red bar): for Stop everything, once Rust has one.
pub fn stop_helper() -> bool {
    real().0.stop()
}

fn os_key(env: &Env) -> &'static str {
    match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    }
}

fn own_pids() -> Vec<u32> {
    #[cfg(unix)]
    let parent = std::os::unix::process::parent_id();
    #[cfg(not(unix))]
    let parent = 0;
    [std::process::id(), parent].into_iter().filter(|p| *p != 0).collect()
}

fn real_ax<'a>(env: &'a Env, stop: &'a AtomicBool, job: &'a str, turn_text: &str, now: i64, look: Option<super::eyes::Look<'a>>) -> Built<Ax<'a>> {
    let Some(m) = env.machine.as_ref() else { return unsupported("the Apps Hand without the computer's details") };
    let os = os_key(env);
    let (driver, state) = real();
    let pids = own_pids();
    let dir = Path::new(&js::string_or_empty(env.cfg.get("dataDir"))).join("helpers");
    driver.set_launch(helper_launch(os, m, &dir, pids.first().copied().unwrap_or(0), pids.get(1).copied().unwrap_or(0)));
    let helper: Arc<dyn Helper> = driver.clone();
    Ok(Ax { cfg: &env.cfg, os, helper, state: state.clone(), stop, job, own_pids: pids, now, turn_text: turn_text.to_string(), open_wait: OPEN_WAIT, open_tries: OPEN_TRIES, look })
}

/// The check for the chat (live.rs tool_now), on the real helper.
pub fn check(env: &Env, name: &str, args: &Value, stop: &AtomicBool, job: &str, turn_text: &str, now: i64) -> Built<Result<Check, String>> {
    Ok(check_with(&real_ax(env, stop, job, turn_text, now, None)?, name, args))
}

/// The run for the chat (live.rs tool_now), on the real helper.
pub fn run(env: &Env, name: &str, args: &Value, stop: &AtomicBool, job: &str, picked: Option<Picked>, streak: bool, now: i64, look: Option<super::eyes::Look>) -> Built<Result<(String, Vec<Value>), String>> {
    Ok(run_with(&real_ax(env, stop, job, "", now, look)?, name, args, picked, streak))
}

/// The user took back the mouse during this job, not yet told to the chat: how ("pressed Esc", "moved the mouse").
/// The chat gets an apps-stopped event and the job's "Allow the rest" for apps ends (live.rs).
pub fn took_back(job: &str) -> Option<String> {
    let (driver, state) = real();
    let ax_events = driver.events();
    let mut st = state.lock().unwrap();
    for m in ax_events {
        match m.get("event").and_then(Value::as_str) {
            Some("stopped") => {
                st.driving = false;
                if let Some(j) = st.last_job.clone() {
                    st.stopped_job = Some(j.clone());
                    st.told = Some((j, if m["why"] == "esc" { "pressed Esc".into() } else { "moved the mouse".into() }));
                }
            }
            Some("closed") => st.driving = false,
            _ => {}
        }
    }
    match st.told.take() {
        Some((j, why)) if j == job => Some(why),
        other => {
            st.told = other;
            None
        }
    }
}

/// brain-words.js realPcPrompt while the Apps Hand is on: `base` is the line's first part ("You live on ...").
pub fn real_pc_on(base: &str, who: &str, free: bool) -> String {
    format!(
        "{base} Being inside the PC is exactly why you can drive it: with the Apps hand on you really do take the wheel. When {who} says drive, take control, take the wheel, use my screen or do it in <an app>, be keen and start at once{}: open_app, then app_look, then app_act (add them with use_tools apps if they aren't here).{} When the Apps hand is on, don't refuse to drive, and never say a step worked unless its result says so.",
        if free { " (you work without asking right now, so go ahead and do each step; each one is logged)" } else { " by showing the first step's card" },
        if free { String::new() } else { format!(" Nothing happens on the PC until {who} clicks it.") }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    type Answer = Box<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

    /// A fake helper: answers each request from a function, keeps what it was asked, and holds events to hand out.
    struct FakeHelper {
        answer: Answer,
        asked: Mutex<Vec<(String, Value)>>,
        events: Mutex<Vec<Value>>,
        stops: AtomicU64,
    }

    impl FakeHelper {
        fn new(answer: impl Fn(&str, &Value) -> Result<Value, String> + Send + Sync + 'static) -> Arc<FakeHelper> {
            Arc::new(FakeHelper { answer: Box::new(answer), asked: Mutex::new(Vec::new()), events: Mutex::new(Vec::new()), stops: AtomicU64::new(0) })
        }
        fn ops(&self) -> Vec<String> {
            self.asked.lock().unwrap().iter().map(|(o, _)| o.clone()).collect()
        }
    }

    impl Helper for FakeHelper {
        fn request(&self, op: &str, data: Value, _t: Duration, _s: &AtomicBool) -> Result<Value, String> {
            self.asked.lock().unwrap().push((op.to_string(), data.clone()));
            (self.answer)(op, &data)
        }
        fn events(&self) -> Vec<Value> {
            std::mem::take(&mut self.events.lock().unwrap())
        }
        fn stop(&self) -> bool {
            self.stops.fetch_add(1, Ordering::SeqCst);
            true
        }
    }

    fn cfg_on() -> Value {
        json!({ "userName": "Sam", "dataDir": "/nonexistent-data", "hands": { "enabled": true, "apps": { "on": true } } })
    }

    fn ax<'a>(cfg: &'a Value, helper: Arc<FakeHelper>, state: Arc<Mutex<State>>, stop: &'a AtomicBool) -> Ax<'a> {
        Ax { cfg, os: "linux", helper, state, stop, job: "job-1", own_pids: vec![4242], now: 1_000, turn_text: String::new(), open_wait: Duration::ZERO, open_tries: 3, look: None }
    }

    #[test]
    fn blocked_apps_and_windows() {
        assert_eq!(blocked_app("Terminal"), "Terminal is off limits to the Apps hand.");
        assert_eq!(blocked_app("Registry Editor"), "Registry Editor is off limits to the Apps hand.");
        assert_eq!(blocked_app(" Settings "), " Settings  is off limits to the Apps hand.");
        assert_eq!(blocked_app("Settings Sync Helper"), "");
        assert_eq!(blocked_app("Text Editor"), "");
        assert_eq!(blocked_app("Blender"), "");
        let own = [4242];
        assert_eq!(blocked_window(None, &own), "That window is gone.");
        assert_eq!(blocked_window(Some(&json!({ "process": "x", "title": "t", "pid": 4242 })), &own), OWN_WINDOW);
        assert_eq!(blocked_window(Some(&json!({ "process": "Lightsmith.exe", "title": "Lightsmith", "pid": 1 })), &own), OWN_WINDOW);
        assert!(blocked_window(Some(&json!({ "process": "WindowsTerminal.exe", "title": "PowerShell", "pid": 1 })), &own).starts_with("Terminals are off limits"));
        assert!(blocked_window(Some(&json!({ "process": "gnome-terminal-server", "title": "x", "pid": 1 })), &own).starts_with("Terminals are off limits"));
        assert_eq!(blocked_window(Some(&json!({ "process": "regedit", "title": "Registry", "pid": 1 })), &own), "regedit is off limits (admin, security or password app).");
        assert_eq!(blocked_window(Some(&json!({ "process": "keychain access", "title": "x", "pid": 1 })), &own), "keychain access is off limits (admin, security or password app).");
        assert!(blocked_window(Some(&json!({ "process": "firefox", "title": "Enter your Password", "pid": 1 })), &own).contains("password or security prompt"));
        assert_eq!(blocked_window(Some(&json!({ "process": "notepad", "title": "Untitled - Notepad", "pid": 1 })), &own), "");
    }

    #[test]
    fn dont_send_anything_out() {
        let cfg = cfg_on();
        let chrome = json!({ "process": "chrome.exe", "title": "Mail" });
        let t = send_out_block(&cfg, Some(&chrome), "type", "", "");
        assert_eq!(t, "chrome.exe can send things off this computer, and \"Don't send anything out\" is on (Settings, Hands), so Bob doesn't type or press keys there.");
        assert!(send_out_block(&cfg, Some(&chrome), "keys", "", "").ends_with("type or press keys there."));
        assert!(send_out_block(&cfg, Some(&chrome), "click_at", "", "").contains("click by name instead"));
        assert!(send_out_block(&cfg, Some(&chrome), "click", "Send", "").ends_with("so Bob doesn't click that."));
        assert!(send_out_block(&cfg, Some(&chrome), "click", "", "btnUpload").is_empty(), "\\b needs a word edge, as in JS");
        assert_eq!(send_out_block(&cfg, Some(&chrome), "click", "Open file", ""), "");
        assert_eq!(send_out_block(&cfg, Some(&json!({ "process": "notepad" })), "type", "", ""), "");
        assert!(!send_out_block(&cfg, Some(&json!({ "process": "Google Chrome" })), "type", "", "").is_empty());
        let mut off = cfg.clone();
        off["hands"]["limits"] = json!({ "sendOut": false });
        assert_eq!(send_out_block(&off, Some(&chrome), "type", "", ""), "");
    }

    #[test]
    fn keys() {
        assert_eq!(keys_for("Enter").unwrap(), "{ENTER}");
        assert_eq!(keys_for("Ctrl+S").unwrap(), "^s");
        assert_eq!(keys_for("cmd + shift + z").unwrap(), "^+z");
        assert_eq!(keys_for("Alt+F4").unwrap(), "%{F4}");
        assert_eq!(keys_for("f12").unwrap(), "{F12}");
        assert_eq!(keys_for("ctrl+n").unwrap(), "^n");
        assert_eq!(keys_for("space").unwrap(), " ");
        assert_eq!(keys_for("win+r").unwrap_err(), "Bob never presses the Windows key.");
        assert_eq!(keys_for("ctrl+alt+t").unwrap_err(), "Bob never presses Ctrl+Alt combinations.");
        assert_eq!(keys_for("hyper+a").unwrap_err(), "Unknown key \"hyper\".");
        assert_eq!(keys_for("f13").unwrap_err(), "Bob doesn't press \"f13\".");
        assert!(keys_for("").is_err());
        assert!(keys_for("a+b+c+d").is_err());
    }

    #[test]
    fn plain_text_and_no_save() {
        let md = "# Shopping\n\n* **milk** and _eggs_\n+ `bread`\n> a quote\n---\nSee [the shop](https://shop.example)\n```\ncode\n```\n";
        assert_eq!(plain_text(md), "Shopping\n\n- milk and eggs\n- bread\na quote\n\nSee the shop (https://shop.example)\ncode\n");
        assert!(says_no_save("Type it into Notepad but don't save it"));
        assert!(says_no_save("no need for a file"));
        assert!(!says_no_save("Type my shopping list into Notepad"));
        assert!(!says_no_save("this would not save me any time"));
    }

    #[test]
    fn approval_groups_and_summaries() {
        assert_eq!(approval_group("open_app", &json!({ "name": "Blender" })), "apps-open:blender");
        assert_eq!(approval_group("app_look", &json!({})), "apps-look:*");
        assert_eq!(approval_group("app_act", &json!({ "window": "Notepad" })), "apps-act:notepad");
        assert_eq!(summary("open_app", &json!({ "name": "Terminal" })), "apps: open Terminal");
        assert_eq!(summary("app_look", &json!({})), "apps: look (windows)");
        assert_eq!(summary("app_act", &json!({ "action": "click_at", "x": 3, "y": 4, "window": "Paint" })), "apps: click_at 3, 4 in Paint");
        assert_eq!(summary("app_act", &json!({ "action": "click", "name": "OK", "window": "Notepad" })), "apps: click \"OK\" in Notepad");
    }

    #[test]
    fn a_blocked_app_is_refused_before_the_helper_starts() {
        let cfg = cfg_on();
        let h = FakeHelper::new(|_, _| panic!("no helper for a blocked app"));
        let stop = AtomicBool::new(false);
        let a = ax(&cfg, h.clone(), Default::default(), &stop);
        assert_eq!(open_check(&a, &json!({ "name": "Terminal" })).unwrap_err(), "Terminal is off limits to the Apps hand.");
        assert_eq!(open_check(&a, &json!({})).unwrap_err(), "Say which app.");
        // Listing windows asks on a card first; nothing starts until the run.
        let c = look_check(&a, &json!({})).unwrap();
        assert_eq!(c.text, "See which windows are open (just their titles).");
        assert_eq!(c.extra, json!({ "command": "List open windows", "cwd": "your desktop", "button": "Allow", "hand": true }));
        assert!(h.ops().is_empty());
    }

    #[test]
    fn the_hand_off_refuses_and_stops_the_helper() {
        let mut cfg = cfg_on();
        cfg["hands"]["apps"]["on"] = json!(false);
        let h = FakeHelper::new(|_, _| panic!("not asked"));
        let stop = AtomicBool::new(false);
        let a = ax(&cfg, h.clone(), Default::default(), &stop);
        assert_eq!(look_check(&a, &json!({})).unwrap_err(), hands::hand_off_why(&cfg, "apps", "linux"));
        assert_eq!(h.stops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_helper_that_cant_start_says_why() {
        // No desktop: the helper answers nothing but its reason, which the tools pass on word for word.
        let cfg = cfg_on();
        let why = "The Linux apps helper needs PyGObject and AT-SPI (Debian/Ubuntu: sudo apt install python3-gi gir1.2-atspi-2.0).";
        let h = FakeHelper::new(move |_, _| Err(why.to_string()));
        let stop = AtomicBool::new(false);
        let a = ax(&cfg, h, Default::default(), &stop);
        assert_eq!(open_check(&a, &json!({ "name": "Text Editor" })).unwrap_err(), why);
        assert_eq!(look_run(&a, &json!({}), &mut Picked::default(), &mut Vec::new()).unwrap_err(), why);
    }

    fn desktop(windows: Arc<Mutex<Vec<Value>>>) -> Arc<FakeHelper> {
        FakeHelper::new(move |op, data| match op {
            "apps" => Ok(json!({ "ok": true, "apps": [{ "name": "Text Editor", "appId": "org.gnome.TextEditor.desktop" }, { "name": "Terminal", "appId": "term.desktop" }] })),
            "windows" => Ok(json!({ "ok": true, "windows": windows.lock().unwrap().clone() })),
            "open" => {
                windows.lock().unwrap().push(json!({ "hwnd": 7, "title": "Untitled - Text Editor", "process": "gnome-text-editor", "pid": 99 }));
                Ok(json!({ "ok": true }))
            }
            "look" => Ok(json!({ "ok": true, "items": [{ "type": "Button", "name": "Save", "enabled": true }, { "type": "Document", "name": "Text", "typable": true }, { "type": "Edit", "name": "Password", "password": true, "typable": true }] })),
            "resolve" => Ok(json!({ "ok": true, "label": format!("{} \"{}\"", data["target"]["type"].as_str().unwrap_or(""), data["target"]["name"].as_str().unwrap_or("")) })),
            "drive" => Ok(json!({ "ok": true })),
            "act" => Ok(json!({ "ok": true, "did": "clicked Save" })),
            _ => Err(format!("unknown op {op}")),
        })
    }

    #[test]
    fn open_look_and_click() {
        let cfg = cfg_on();
        let wins = Arc::new(Mutex::new(vec![json!({ "hwnd": 3, "title": "Files", "process": "nautilus", "pid": 50 }), json!({ "hwnd": 4, "title": "bash", "process": "gnome-terminal-server", "pid": 51 })]));
        let h = desktop(wins.clone());
        let stop = AtomicBool::new(false);
        let state: Arc<Mutex<State>> = Default::default();
        let a = ax(&cfg, h.clone(), state, &stop);
        let c = open_check(&a, &json!({ "name": "text" })).unwrap();
        assert_eq!(c.text, "Open Text Editor (as you, not as administrator; if it asks for your password, the desktop asks you).");
        assert_eq!(c.extra["command"], "Open Text Editor");
        assert_eq!(c.extra["cwd"], "the app menu");
        let mut p = c.picked;
        assert_eq!(open_run(&a, &mut p).unwrap(), "Opened Text Editor: its window \"Untitled - Text Editor\" is open. Use app_look on it before clicking or typing.");
        // The terminal's window is never listed.
        let list = look_run(&a, &json!({}), &mut Picked::default(), &mut Vec::new()).unwrap();
        assert_eq!(list, "Open windows:\n- Files (nautilus)\n- Untitled - Text Editor (gnome-text-editor)");
        let c = look_check(&a, &json!({ "window": "text editor" })).unwrap();
        assert_eq!(c.extra["command"], "Look at Untitled - Text Editor");
        let mut p = c.picked;
        let seen = look_run(&a, &json!({ "window": "text editor" }), &mut p, &mut Vec::new()).unwrap();
        assert!(seen.starts_with("Window: Untitled - Text Editor (gnome-text-editor)\nYou can type in: Document \"Text\". Anything else is for clicking or reading.\n- Document \"Text\" (you can type here)\n- Button \"Save\"\n- Edit \"Password\" (password field: never typed in)\n"), "{seen}");
        // A click shows what it lands on, then drives only for the action.
        let args = json!({ "window": "text editor", "action": "click", "type": "Button", "name": "Save" });
        let c = act_check(&a, &args).unwrap();
        assert_eq!(c.text, format!("Click Button \"Save\" in Untitled - Text Editor (gnome-text-editor). {RED_BAR}"));
        let mut p = c.picked;
        h.asked.lock().unwrap().clear();
        assert_eq!(act_run(&a, &args, &mut p, false).unwrap(), "Done: clicked Save. Use app_look to check the result if it matters.");
        assert_eq!(h.ops(), ["windows", "drive", "act", "drive"]);
        let asked = h.asked.lock().unwrap().clone();
        assert_eq!(asked[1].1, json!({ "on": true }));
        assert_eq!(asked[2].1["expect"], "Button \"Save\"");
        assert_eq!(asked[3].1, json!({ "on": false }));
        // A terminal by its window title is refused.
        assert!(act_check(&a, &json!({ "window": "bash", "action": "click", "name": "x" })).unwrap_err().starts_with("Terminals are off limits"));
        // Without an approved target nothing happens.
        assert!(act_run(&a, &json!({ "window": "text editor", "action": "click", "name": "Save" }), &mut Picked::default(), false).unwrap_err().starts_with("Bob had no approved target"));
        // With the eyes check asked for and no vision model, the result says it wasn't checked.
        let args = json!({ "window": "text editor", "action": "click", "name": "Save", "expect": "saved" });
        let mut p = act_check(&a, &args).unwrap().picked;
        assert!(act_run(&a, &args, &mut p, false).unwrap().ends_with("\n(Not checked by eye: no model is picked for \"Seeing pictures\" (Settings, Models), so the result can't be checked by looking; Sam can pick a vision model there.)"));
    }

    #[test]
    fn typing_in_a_browser_is_refused_while_nothing_goes_out() {
        let cfg = cfg_on();
        let wins = Arc::new(Mutex::new(vec![json!({ "hwnd": 9, "title": "Inbox - Firefox", "process": "firefox", "pid": 60 })]));
        let h = desktop(wins);
        let stop = AtomicBool::new(false);
        let a = ax(&cfg, h, Default::default(), &stop);
        let e = act_check(&a, &json!({ "window": "inbox", "action": "type", "type": "Edit", "name": "To", "text": "hi" })).unwrap_err();
        assert!(e.starts_with("firefox can send things off this computer"), "{e}");
        let e = act_check(&a, &json!({ "window": "inbox", "action": "click_at", "x": 5, "y": 5 })).unwrap_err();
        assert!(e.contains("click by name instead"), "{e}");
    }

    #[test]
    fn an_old_page_in_a_plain_text_app_is_not_typed_into() {
        let cfg = cfg_on();
        let wins = Arc::new(Mutex::new(vec![json!({ "hwnd": 5, "title": "*notes - Mousepad", "process": "mousepad", "pid": 70 })]));
        let h = desktop(wins);
        let stop = AtomicBool::new(false);
        let a = ax(&cfg, h, Default::default(), &stop);
        let e = act_check(&a, &json!({ "window": "mousepad", "action": "type", "type": "Document", "name": "Text", "text": "hi" })).unwrap_err();
        assert!(e.starts_with("That mousepad window is showing \"notes\", a page that was already open (maybe an unsaved note of Sam's)"), "{e}");
        // ctrl+n (a new blank page) is fine there.
        assert!(act_check(&a, &json!({ "window": "mousepad", "action": "keys", "keys": "ctrl+n" })).is_ok());
    }

    #[test]
    fn taking_back_the_mouse_ends_the_hand_for_the_job() {
        let cfg = cfg_on();
        let wins = Arc::new(Mutex::new(vec![json!({ "hwnd": 3, "title": "Files", "process": "nautilus", "pid": 50 })]));
        let h = desktop(wins);
        let stop = AtomicBool::new(false);
        let state: Arc<Mutex<State>> = Default::default();
        let a = ax(&cfg, h.clone(), state.clone(), &stop);
        let args = json!({ "window": "files", "action": "click", "name": "Home" });
        let mut p = act_check(&a, &args).unwrap().picked;
        act_run(&a, &args, &mut p, false).unwrap();
        h.events.lock().unwrap().push(json!({ "event": "stopped", "why": "esc" }));
        assert_eq!(act_check(&a, &args).unwrap_err(), "Sam took back the mouse, so Bob stopped using apps for this job. Don't try again; ask what they'd like instead.");
        assert_eq!(state.lock().unwrap().told, Some(("job-1".into(), "pressed Esc".into())));
        // Another job may use the Hand again.
        let b = Ax { job: "job-2", ..ax(&cfg, h, state, &stop) };
        assert!(act_check(&b, &args).is_ok());
    }

    // ------------------------------------------------ the driver and its JSON lines, with a fake helper process

    /// Bytes the fake process writes, read by the driver as the helper's output.
    struct Pipe(mpsc::Receiver<Vec<u8>>, Vec<u8>);
    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            while self.1.is_empty() {
                match self.0.recv() {
                    Ok(b) => self.1 = b,
                    Err(_) => return Ok(0),
                }
            }
            let n = buf.len().min(self.1.len());
            buf[..n].copy_from_slice(&self.1[..n]);
            self.1.drain(..n);
            Ok(n)
        }
    }

    /// The fake process's input: each line goes to `answer`, whose lines go back out. None ends the process.
    struct Input {
        out: Option<mpsc::Sender<Vec<u8>>>,
        answer: Arc<dyn Fn(&Value) -> Option<Vec<String>> + Send + Sync>,
        got: Arc<Mutex<Vec<Value>>>,
        buf: Vec<u8>,
    }
    impl Write for Input {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.buf.extend_from_slice(b);
            while let Some(i) = self.buf.iter().position(|c| *c == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                let m: Value = serde_json::from_slice(&line).unwrap();
                self.got.lock().unwrap().push(m.clone());
                match (self.answer)(&m) {
                    Some(lines) => {
                        if let Some(o) = &self.out {
                            for l in lines {
                                let _ = o.send(format!("{l}\n").into_bytes());
                            }
                        }
                    }
                    None => self.out = None,
                }
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct FakeSpawner {
        answer: Arc<dyn Fn(&Value) -> Option<Vec<String>> + Send + Sync>,
        /// Lines written before any request (the Linux helper's "broken" when it has no desktop), then it ends.
        first: Vec<String>,
        fail: Option<String>,
        got: Arc<Mutex<Vec<Value>>>,
        starts: AtomicU64,
        launched: Mutex<Vec<Launch>>,
    }
    impl Spawner for FakeSpawner {
        fn spawn(&self, launch: &Launch) -> Result<Proc, String> {
            self.launched.lock().unwrap().push(launch.clone());
            if let Some(e) = &self.fail {
                return Err(e.clone());
            }
            self.starts.fetch_add(1, Ordering::SeqCst);
            let (tx, rx) = mpsc::channel();
            let out = if self.first.is_empty() {
                Some(tx)
            } else {
                for l in &self.first {
                    tx.send(format!("{l}\n").into_bytes()).unwrap();
                }
                None
            };
            Ok(Proc { stdin: Box::new(Input { out, answer: self.answer.clone(), got: self.got.clone(), buf: Vec::new() }), stdout: Box::new(Pipe(rx, Vec::new())), kill: Box::new(|| {}) })
        }
    }

    fn spawner(answer: impl Fn(&Value) -> Option<Vec<String>> + Send + Sync + 'static) -> Arc<FakeSpawner> {
        Arc::new(FakeSpawner { answer: Arc::new(answer), first: Vec::new(), fail: None, got: Default::default(), starts: AtomicU64::new(0), launched: Default::default() })
    }

    fn launch() -> Launch {
        Launch { cmd: vec!["fake".into()], file: PathBuf::from("/nonexistent/helper"), body: "" }
    }

    #[test]
    fn the_driver_matches_answers_and_keeps_events() {
        let sp = spawner(|m| {
            let id = m["id"].clone();
            Some(match m["op"].as_str() {
                Some("windows") => vec![json!({ "event": "stopped", "why": "mouse" }).to_string(), json!({ "id": "other", "ok": true }).to_string(), json!({ "id": id, "ok": true, "windows": [{ "hwnd": 1, "title": "A" }] }).to_string()],
                Some("act") => vec![json!({ "id": id, "ok": false, "error": "Stopped: you took back control." }).to_string()],
                Some("quit") => return None,
                _ => vec![json!({ "id": id, "ok": false }).to_string()],
            })
        });
        let d = Driver::new(sp.clone(), IDLE);
        d.set_launch(launch());
        let stop = AtomicBool::new(false);
        let r = d.request("windows", json!({ "x": 1 }), Duration::from_secs(5), &stop).unwrap();
        assert_eq!(r["windows"][0]["title"], "A");
        let first = sp.got.lock().unwrap()[0].clone();
        assert_eq!(first.as_object().unwrap().keys().cloned().collect::<Vec<_>>(), ["id", "op", "x"]);
        assert_eq!(d.events(), vec![json!({ "event": "stopped", "why": "mouse" })]);
        assert_eq!(d.request("act", json!({}), Duration::from_secs(5), &stop).unwrap_err(), "Stopped: you took back control.");
        assert_eq!(d.request("look", json!({}), Duration::from_secs(5), &stop).unwrap_err(), "The app did not answer.");
        assert_eq!(sp.starts.load(Ordering::SeqCst), 1, "one helper for all the requests");
        assert!(d.stop());
        assert_eq!(sp.got.lock().unwrap().last().unwrap(), &json!({ "id": "bye", "op": "quit" }));
        assert!(!d.running());
        assert!(!d.stop());
    }

    #[test]
    fn the_driver_passes_on_why_the_helper_cant_run() {
        // The Linux helper on a computer with no desktop says what it misses, then ends.
        let why = "The Linux apps helper needs PyGObject and AT-SPI (Debian/Ubuntu: sudo apt install python3-gi gir1.2-atspi-2.0). no gi";
        let sp = Arc::new(FakeSpawner { answer: Arc::new(|_| Some(Vec::new())), first: vec![json!({ "event": "broken", "error": why }).to_string()], fail: None, got: Default::default(), starts: AtomicU64::new(0), launched: Default::default() });
        let d = Driver::new(sp, IDLE);
        d.set_launch(launch());
        let stop = AtomicBool::new(false);
        assert_eq!(d.request("windows", json!({}), Duration::from_secs(5), &stop).unwrap_err(), why);
        assert!(d.events().contains(&json!({ "event": "closed" })));
        // A program that doesn't start at all.
        let sp = Arc::new(FakeSpawner { answer: Arc::new(|_| Some(Vec::new())), first: Vec::new(), fail: Some("No such file or directory (os error 2)".into()), got: Default::default(), starts: AtomicU64::new(0), launched: Default::default() });
        let d = Driver::new(sp, IDLE);
        d.set_launch(launch());
        assert_eq!(d.request("apps", json!({}), Duration::from_secs(5), &stop).unwrap_err(), "The apps helper didn't start: No such file or directory (os error 2)");
    }

    #[test]
    fn the_driver_times_out_stops_with_the_job_and_when_idle() {
        let sp = spawner(|m| if m["op"] == "quit" { None } else { Some(Vec::new()) });
        let d = Driver::new(sp.clone(), Duration::from_millis(300));
        d.set_launch(launch());
        let stop = AtomicBool::new(false);
        assert_eq!(d.request("look", json!({}), Duration::from_millis(200), &stop).unwrap_err(), "The app took too long to answer.");
        assert!(d.running());
        // Unused for the idle time: the helper goes.
        let t = Instant::now();
        while d.running() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!d.running());
        // Stop pressed while it works: the helper goes at once.
        stop.store(true, Ordering::SeqCst);
        assert_eq!(d.request("act", json!({}), Duration::from_secs(5), &stop).unwrap_err(), "Stopped.");
        assert!(!d.running());
        assert_eq!(sp.starts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_helper_for_each_computer() {
        let mut m = crate::Machine::test();
        let dir = Path::new("/data/helpers");
        let l = helper_launch("linux", &m, dir, 10, 9);
        let script = dir.join("bob-apps-linux.py").display().to_string();
        assert_eq!(l.cmd, ["python3", script.as_str(), "--bob-pid", "10", "--bob-parent", "9"]);
        assert_eq!(l.body, HELPER_LINUX);
        m.outside_exists = |p| p == Path::new("/usr/bin/python3");
        assert_eq!(helper_launch("linux", &m, dir, 10, 9).cmd[0], "/usr/bin/python3");
        m.env.insert("BOB_APPS_PYTHON".into(), "/opt/py/bin/python3".into());
        assert_eq!(helper_launch("linux", &m, dir, 10, 9).cmd[0], "/opt/py/bin/python3");
        let l = helper_launch("mac", &m, dir, 10, 9);
        let mac = dir.join("bob-apps-mac.js").display().to_string();
        assert_eq!(l.cmd, ["/usr/bin/osascript", "-l", "JavaScript", mac.as_str(), "10", "9"]);
        m.env.insert("SystemRoot".into(), "D:\\Win".into());
        let l = helper_launch("win", &m, dir, 10, 9);
        assert_eq!(l.cmd[0], "D:\\Win\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        let win = dir.join("bob-apps.ps1").display().to_string();
        assert_eq!(&l.cmd[1..8], ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-STA", "-File", win.as_str()]);
        assert_eq!(&l.cmd[8..], ["-BobPid", "10", "-BobParent", "9"]);
        // The helpers show Lightsmith's words on screen, not Bob's.
        for h in [HELPER_WIN, HELPER_MAC, HELPER_LINUX] {
            assert!(!h.contains("Bob is driving"));
            assert!(h.contains("Lightsmith is in control.  Move the mouse or press Esc to take back control."));
        }
    }

    #[test]
    fn the_real_pc_line() {
        let base = "\n\nYou live on Sam's real {{PC}}; the apps, windows and files are real, not a simulation. Never call the PC simulated or virtual.";
        let l = real_pc_on(base, "Sam", false);
        assert!(l.ends_with("be keen and start at once by showing the first step's card: open_app, then app_look, then app_act (add them with use_tools apps if they aren't here). Nothing happens on the PC until Sam clicks it. When the Apps hand is on, don't refuse to drive, and never say a step worked unless its result says so."));
        assert!(real_pc_on(base, "Sam", true).contains("(you work without asking right now, so go ahead and do each step; each one is logged): open_app"));
    }
}
