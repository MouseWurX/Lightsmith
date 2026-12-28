// The Browser Hand ("Use a browser"): browser_open, browser_read and browser_act (Bob's hands-browser.js at
// MouseWurX/Bob 4ac3ae6), with the driver Bob had in its Electron window (electron/browser-window.cjs) rebuilt over the
// Chrome DevTools Protocol (browser_cdp.rs).
//
// The assistant gets a browser window of its own: the computer's own Microsoft Edge, Google Chrome or Chromium,
// started as a separate program with a throwaway profile in the data folder (none of the person's cookies, sign-ins or
// history), switches that stop it calling home, and a visible window. It opens a page, reads it as text plus a
// numbered list of what can be used (links, buttons, fields, boxes), and clicks, types, scrolls or presses keys by
// number, one approved action at a time.
//
// Rules kept here (the driver keeps its own: no downloads, no pop-ups, no permission prompts, http(s) only, never the
// brain's own pages):
// - Never the brain's own pages, never file:, chrome:, about: or javascript: addresses (url_problem).
// - "Don't send anything out" (hard limit, on by default): open, read, scroll, click links and type into a search box,
//   but no other fields, no Enter outside a search box, no Send, Post, Submit, Upload, Buy or Pay, no file pickers
//   (browser_block). Off: all of that is allowed, still one card each.
// - "Never type into password fields" holds here too.
// - A robot check (a CAPTCHA) is never done by the assistant: reading, scrolling and going back still work.
//
// The browser stops when the job is stopped (Desk::stop), when the Hand is off (the next call, and the idle watch), after
// IDLE unused, and when the brain's process ends (browser_cdp.rs: a watch process on Mac and Linux, a job object on
// Windows).
//
// Differences from Bob, all because Lightsmith has no Electron window:
// - Private web: the profile is always a throwaway one (Bob kept one between runs unless Private web was on); a route
//   (proxy or Tor) is passed to the browser, and WebRTC keeps to it. Bob's tracker list and third-party cookie refusal
//   are not ported to this browser.
// - The window keeps the browser's own title (Bob titled its window "Bob is browsing").

use super::{Built, Env};
use crate::js;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const TOOLS: &[&str] = &["browser_open", "browser_read", "browser_act"];
/// Characters of page text per part (like fetch_page).
const MAX_PAGE: usize = 15000;
/// Things the assistant can use, per read.
pub const MAX_ITEMS: usize = 150;
pub const KEYS: &[&str] = &["enter", "tab", "esc", "escape", "up", "down", "left", "right", "pageup", "pagedown", "home", "end", "backspace", "delete", "space"];
/// The browser is closed after this long unused.
pub const IDLE: Duration = Duration::from_secs(10 * 60);

/// Buttons that send things off the computer: never pressed while "Don't send anything out" is on.
const SEND_BUTTON: &str = r"\b(send|post|submit|upload|share|publish|reply|tweet|comment|attach|buy|pay|checkout|order|confirm|subscribe|sign ?up|register|apply|donate|purchase|place order|add to (?:cart|basket)|transfer|book now)\b";
const SEARCH_LIKE: &str = r"\b(search|query|find|look ?up|keywords?)\b|^q$";

/// hands-browser.js ROBOT_CHECK_LINE, in Lightsmith's words (house.rs TOOLS).
pub const ROBOT_CHECK_LINE: &str = "This page is a CAPTCHA, which only a person may complete; CAPTCHAs are never bypassed. Say so plainly.";
/// Bob's "only inside Bob's app" line, in Lightsmith's words: here the browser is the computer's own (house.rs TOOLS).
pub const NO_BROWSER: &str = "No browser is installed for the Browser Hand: it needs Microsoft Edge, Google Chrome or Chromium on this computer. Say so plainly; fetch_page can still read the pages as text.";
const CLOSED: &str = "Bob's browser window is closed. Open a page first (browser_open).";

// ---------------------------------------------------------------- the driver

/// One action on the page (browser-window.cjs act).
#[derive(Debug, Clone, PartialEq)]
pub struct Act {
    pub action: String,
    pub n: Option<i64>,
    pub text: String,
    pub key: String,
    pub option: String,
    pub direction: String,
}

/// The browser itself: Bob's Electron window, here the computer's own browser through the DevTools Protocol
/// (browser_cdp.rs), or a fake in tests.
pub trait Driver: Send + Sync {
    /// Opens the address and waits for it to load: { url, title }.
    fn open(&self, url: &str, stop: &AtomicBool) -> Result<Value, String>;
    /// The page's text and the numbered things on it: { url, title, text, items }.
    fn snapshot(&self, max: usize) -> Result<Value, String>;
    /// Does one thing and waits for the page to settle: { did, url, title }.
    fn act(&self, a: &Act, stop: &AtomicBool) -> Result<Value, String>;
    /// A picture of the page, saved as PNG.
    fn picture(&self, file: &Path) -> Result<(), String>;
    /// The page's HTML, only to see whether a robot check is on it.
    fn html(&self) -> Result<String, String>;
    fn close(&self);
    fn is_open(&self) -> bool;
}

/// How the Hand reaches a browser: the real one (Real) or a fake in tests.
pub trait Way: Send + Sync {
    /// Ok when there is a browser to use (Bob: inside Bob's app), else why not.
    fn found(&self) -> Result<(), String>;
    /// The browser running now, or a fresh one. `route`: Private web's proxy; `private`: Private web on.
    fn start(&self, route: &str, private: bool) -> Result<Arc<dyn Driver>, String>;
    /// The browser running now, if any.
    fn current(&self) -> Option<Arc<dyn Driver>>;
    /// Stops the browser, if one runs.
    fn close(&self);
}

/// What the Hand remembers about the page between calls (hands-browser.js state).
#[derive(Default)]
pub struct Page {
    pub items: Vec<Value>,
    pub url: String,
    pub title: String,
    /// What browser_act's check picked, for its run (hands-browser.js ctx.browserItem, browserKey, browserWhat).
    pending: Option<(String, Option<Value>, String, String)>,
}

fn page() -> &'static Mutex<Page> {
    static P: OnceLock<Mutex<Page>> = OnceLock::new();
    P.get_or_init(Default::default)
}

// ---------------------------------------------------------------- rules (pure)

fn re_test(src: &str, flags: &str, text: &str) -> bool {
    super::jsre::test(src, flags, text)
}

/// hands-browser.js searchLike: a search box, by what the page says or its name, id or placeholder.
pub fn search_like(item: &Value) -> bool {
    item["search"] == true || ["name", "id", "placeholder"].iter().any(|k| re_test(SEARCH_LIKE, "i", js::trim(&js::string_or_empty(item.get(*k)))))
}

/// hands-browser.js hostOf: the site's name without www, or "the page".
pub fn host_of(url: &str) -> String {
    match super::web::Url::parse(url) {
        Some(u) => u.hostname().strip_prefix("www.").unwrap_or(u.hostname()).to_string(),
        None => "the page".into(),
    }
}

/// The port of an address, the usual one when none is written.
fn port_of(u: &super::web::Url) -> u16 {
    let hp = u.host_port();
    match hp.strip_prefix(u.hostname()).and_then(|p| p.strip_prefix(':')) {
        Some(p) => p.parse().unwrap_or(0),
        None if u.protocol() == "https:" => 443,
        None => 80,
    }
}

/// hands-browser.js urlProblem: why an address can't be opened ("" when it can). The brain's own port is never
/// opened: the assistant can't approve its own cards.
pub fn url_problem(cfg: &Value, url: &str) -> String {
    let t = js::trim(url);
    let Some(u) = super::web::Url::parse(t) else {
        return format!("\"{}\" isn't a web address. Give a full address like https://example.com.", js::slice(url, 80));
    };
    let proto = u.protocol();
    if proto != "http:" && proto != "https:" {
        return format!("Bob's browser only opens http and https pages, not {} addresses.", proto.trim_end_matches(':'));
    }
    let host = u.hostname().to_lowercase();
    let own = cfg.get("port").map(|p| js::number(Some(p))).filter(|n| *n > 0.0).unwrap_or(f64::from(crate::home_find::PORT)) as u16;
    if ["localhost", "127.0.0.1", "[::1]", "::1", "0.0.0.0"].contains(&host.as_str()) && port_of(&u) == own {
        return "That's Bob's own page. Bob never opens or clicks his own pages.".into();
    }
    if no_internet::blocks(&host, cfg) {
        return no_internet::blocked_line(&host);
    }
    String::new()
}

/// Whether the browser may go to an address at all (the window's own rule, browser-window.cjs okUrl, plus No
/// internet's gate): checked by the driver on every page the browser loads.
pub fn nav_ok(cfg: &Value, url: &str) -> bool {
    url_problem(cfg, url).is_empty()
}

/// hands-browser.js browserBlock: why an action is refused by a hard limit ("" when it's fine).
pub fn browser_block(cfg: &Value, action: &str, item: &Value, host: &str) -> String {
    if item["file"] == true {
        return "That is a file picker. Bob never uploads or picks files in the browser.".into();
    }
    if (action == "type" || action == "keys") && item["password"] == true && crate::hands::limit_on(cfg, "passwords") {
        return "Bob never types into password fields (\"Never type into password fields\" is on in Settings, Hands).".into();
    }
    if !crate::hands::limit_on(cfg, "sendOut") {
        return String::new();
    }
    let what = "\"Don't send anything out\" is on (Settings, Hands)";
    if action == "type" && !search_like(item) {
        let name = if js::truthy(item.get("name")) { js::string(item.get("name")) } else { "that field".into() };
        return format!("{what}, so Bob only types into search boxes in the browser, and \"{name}\" isn't one.");
    }
    if action == "keys" && re_test("^(enter|return)$", "i", &js::string_or_empty(item.get("key"))) && !search_like(item) {
        return format!("{what}, so Bob only presses Enter in a search box.");
    }
    if action == "click" && (item["role"] == "button" || item["role"] == "submit") && re_test(SEND_BUTTON, "i", &js::string_or_empty(item.get("name"))) {
        return format!("{what}, so Bob doesn't press \"{}\"{}.", js::string_or_empty(item.get("name")), if host.is_empty() { String::new() } else { format!(" on {host}") });
    }
    String::new()
}

/// hands-browser.js keyFor: one key by its name, or why not.
pub fn key_for(k: &str) -> Result<String, String> {
    let key: String = k.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if key.is_empty() {
        return Err("Say which key (Enter, Tab, Esc, Up, Down, PageDown...).".into());
    }
    if key.contains('+') {
        return Err("Bob presses single keys in the browser (Enter, Tab, Esc, arrows), not combinations.".into());
    }
    if !KEYS.contains(&key.as_str()) {
        return Err(format!("Bob doesn't press \"{k}\" in the browser. Keys: Enter, Tab, Esc, Up, Down, Left, Right, PageUp, PageDown, Home, End, Backspace, Delete, Space."));
    }
    Ok(if key == "escape" { "esc".into() } else { key })
}

/// hands-browser.js itemLine: one numbered thing on the page.
pub fn item_line(x: &Value) -> String {
    let s = |k: &str| js::string_or_empty(x.get(k));
    let mut o = format!("{}. {}", js::string(x.get("n")), s("role"));
    if js::truthy(x.get("name")) {
        o.push_str(&format!(" \"{}\"", js::slice(&s("name"), 80)));
    }
    if x["password"] == true {
        o.push_str(" (password field: never typed in)");
    } else if x["file"] == true {
        o.push_str(" (file picker: not used)");
    } else if js::truthy(x.get("typable")) {
        o.push_str(if js::truthy(x.get("search")) { " (search box: you can type here)" } else { " (you can type here)" });
    }
    if x["checked"] == true {
        o.push_str(" (ticked)");
    } else if x["checked"] == false {
        o.push_str(" (not ticked)");
    }
    if js::truthy(x.get("disabled")) {
        o.push_str(" (greyed out)");
    }
    if js::truthy(x.get("value")) {
        o.push_str(&format!(" = \"{}\"", js::slice(&s("value"), 60)));
    }
    if let Some(opts) = x["options"].as_array().filter(|o| !o.is_empty()) {
        let shown: Vec<String> = opts.iter().take(12).map(|o| format!("\"{}\"", js::slice(&js::string(Some(o)), 30))).collect();
        o.push_str(&format!(" options: {}{}", shown.join(", "), if opts.len() > 12 { "…" } else { "" }));
    }
    if js::truthy(x.get("href")) {
        o.push_str(&format!(" -> {}", js::slice(&s("href"), 90)));
    }
    o
}

/// hands-browser.js describe: how a card names a thing on the page.
pub fn describe(x: &Value) -> String {
    let role = js::string_or_empty(x.get("role"));
    let name = js::slice(&js::string_or_empty(x.get("name")), 60);
    format!("{} \"{}\"", if role == "link" { "link".to_string() } else { role }, if name.is_empty() { format!("#{}", js::string(x.get("n"))) } else { name })
}

/// `${v}` as a template literal writes it.
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(v) => js::string(Some(v)),
    }
}

/// The three tools' lines in the chat (hands-browser.js summary).
pub fn summary(name: &str, args: &Value) -> String {
    match name {
        "browser_open" => format!("browser: open {}", host_of(&tpl(args.get("url")))),
        "browser_read" => if js::truthy(args.get("ask")) { "browser: look at the page".into() } else { "browser: read the page".into() },
        _ => {
            let n = args.get("n").filter(|v| !v.is_null()).map(|v| format!(" #{}", js::string(Some(v)))).unwrap_or_default();
            let keys = if js::truthy(args.get("keys")) { format!(" {}", js::string(args.get("keys"))) } else { String::new() };
            format!("browser: {}{n}{keys}", tpl(args.get("action")))
        }
    }
}

/// hands-browser.js browserPrompt: the Hand's part of the Hands line.
pub fn prompt_part(cfg: &Value, os: &str) -> String {
    if !crate::hands::hand_on(cfg, "browser", os) {
        return String::new();
    }
    format!(
        " Browser: browser_read, then one browser_act step by number, then read again; pass expect on steps that change the page, and read again when the check says no.{}",
        if crate::hands::limit_on(cfg, "sendOut") { " While \"Don't send anything out\" is on you type only into search boxes and never press Send, Post, Submit, Buy or Upload." } else { "" }
    )
}

/// hands-browser.js approvalGroup: one site's pages to open, and one site's actions.
pub fn approval_group(name: &str, args: &Value) -> String {
    if name == "browser_open" {
        format!("browser-open:{}", host_of(&tpl(args.get("url"))))
    } else {
        format!("browser-act:{}", host_of(&page().lock().unwrap().url))
    }
}

// ---------------------------------------------------------------- eyes (eyes.js)

/// eyes.js eyesWhy: why a look by eye can't happen ('' when the vision model is asked, eyes.rs).
pub fn eyes_why(cfg: &Value) -> String {
    let eyes = js::trim(&js::string_or_empty(js::at(cfg, &["models", "eyes"]))).to_string();
    if eyes.is_empty() {
        let who = if js::truthy(cfg.get("userName")) { js::string(cfg.get("userName")) } else { "the user".into() };
        return format!("no eyes brain is in its slot (Settings, Brains, \"Seeing pictures\"), so Bob can't check his work by looking; {who} can equip a vision brain there");
    }
    if crate::hands::settings(cfg)["eyesCheck"] == false {
        return "\"Visual check\" is off in Settings, Hands".into();
    }
    String::new()
}

// ---------------------------------------------------------------- the tools

/// What a browser job needs: the settings and computer, the way to the browser, the page state, Stop, and where
/// pictures go.
pub struct Bx<'a> {
    pub cfg: &'a Value,
    pub os: &'static str,
    pub way: &'a dyn Way,
    pub page: &'a Mutex<Page>,
    pub stop: &'a AtomicBool,
    /// cfg.painterDir || cfg.dataDir: where a picture of the page is saved.
    pub out_dir: PathBuf,
    pub now: i64,
    /// The vision model, for a look by eye (eyes.rs; None where no chat can ask one).
    pub look: Option<super::eyes::Look<'a>>,
}

impl Bx<'_> {
    fn who(&self) -> String {
        if js::truthy(self.cfg.get("userName")) { js::string(self.cfg.get("userName")) } else { "the user".into() }
    }
    fn log(&self, text: &str) {
        crate::logbook::log(self.cfg, "hands", text);
    }
    /// The Hand switched off: the browser stops, and the call is refused with the reason.
    fn off(&self) -> Result<(), String> {
        if crate::hands::hand_on(self.cfg, "browser", self.os) {
            return Ok(());
        }
        self.way.close();
        Err(crate::hands::hand_off_why(self.cfg, "browser", self.os))
    }
    /// hands-browser.js drv() then the window's wc(): the open browser, or why there is none.
    fn drv(&self) -> Result<Arc<dyn Driver>, String> {
        self.way.found()?;
        self.way.current().filter(|d| d.is_open()).ok_or_else(|| CLOSED.to_string())
    }
    fn where_(&self) -> String {
        let p = self.page.lock().unwrap();
        format!("{} ({})", if p.title.is_empty() { "the page".to_string() } else { format!("\"{}\"", js::slice(&p.title, 80)) }, host_of(&p.url))
    }
    /// hands-browser.js snapshot: where the assistant can type comes first, so a small brain doesn't aim at a label.
    fn snapshot(&self, d: &dyn Driver) -> Result<Value, String> {
        let s = d.snapshot(MAX_ITEMS)?;
        let mut p = self.page.lock().unwrap();
        if js::truthy(s.get("url")) {
            p.url = js::string(s.get("url"));
        }
        p.title = js::string_or_empty(s.get("title"));
        let all: Vec<Value> = s["items"].as_array().cloned().unwrap_or_default().into_iter().filter(|x| x.is_object() && !x["n"].is_null()).collect();
        let typ = |x: &Value| js::truthy(x.get("typable")) && x["password"] != true && x["file"] != true;
        p.items = all.iter().filter(|x| typ(x)).chain(all.iter().filter(|x| !typ(x))).cloned().collect();
        let mut s = s;
        s["items"] = json!(p.items);
        Ok(s)
    }
    fn find_item(&self, n: Option<&Value>) -> Result<Value, String> {
        let want = js::number(n);
        if !(want.fract() == 0.0 && want >= 1.0) {
            return Err("Say which thing by its number from browser_read.".into());
        }
        let p = self.page.lock().unwrap();
        p.items.iter().find(|x| js::number(x.get("n")) == want).cloned().ok_or_else(|| format!("There is no {want} on the page as Bob last read it. Call browser_read to get the current numbers."))
    }
    /// A picture of the page into the chat: (the event, the file).
    fn picture(&self, d: &dyn Driver, emit: &dyn Fn(Value)) -> Result<PathBuf, String> {
        let name = format!("browser-{}.png", self.now);
        let file = self.out_dir.join(&name);
        let _ = std::fs::create_dir_all(&self.out_dir);
        d.picture(&file)?;
        emit(json!({ "type": "image", "url": format!("/images/{}", crate::files::encode_uri_component(&name)), "file": js::ps(&file) }));
        Ok(file)
    }
    /// hands-browser.js onRobotCheck.
    fn on_robot_check(&self, d: &dyn Driver) -> bool {
        d.html().map(|h| !h.is_empty() && !super::web::page_block(200, &h).is_empty()).unwrap_or(false)
    }
    /// Stopped while the browser worked: it is closed (Stop everything closes Bob's window too).
    fn stopped(&self) -> bool {
        if self.stop.load(Ordering::SeqCst) {
            self.way.close();
            return true;
        }
        false
    }
}

/// The card a check asks with: its text and the card's extra fields.
#[derive(Debug)]
pub struct Check {
    pub text: String,
    pub extra: Value,
}

/// browser_open's check.
pub fn open_check(bx: &Bx, args: &Value) -> Result<Check, String> {
    bx.off()?;
    let url = js::trim(&js::string_or_empty(args.get("url"))).to_string();
    let p = url_problem(bx.cfg, &url);
    if !p.is_empty() {
        return Err(p);
    }
    bx.way.found()?;
    let shown = if js::len16(&url) > 120 { format!("{}...", js::slice(&url, 117)) } else { url.clone() };
    Ok(Check { text: format!("Open {shown} in Bob's own browser window."), extra: json!({ "command": format!("Open {}", host_of(&url)), "cwd": "Bob's browser", "button": "Open it", "hand": true }) })
}

/// browser_open.
pub fn open_run(bx: &Bx, args: &Value) -> Result<String, String> {
    bx.off()?;
    let pw = super::web::PrivateWeb::of(bx.cfg);
    let raw = js::trim(&js::string_or_empty(args.get("url"))).to_string();
    let url = if pw.on { super::web::clean_link(&raw) } else { raw };
    let p = url_problem(bx.cfg, &url);
    if !p.is_empty() {
        return Err(p);
    }
    let who = bx.who();
    let failed = |e: String| {
        bx.log(&format!("browser: open {url} failed: {e}"));
        format!("The page didn't open: {e} (That is the real reason. Tell {who} plainly; don't say it opened.)")
    };
    bx.way.found()?;
    let d = bx.way.start(&pw.route, pw.on).map_err(failed)?;
    let r = d.open(&url, bx.stop);
    if bx.stopped() {
        return Err("Stopped.".into());
    }
    let r = r.map_err(failed)?;
    let s = bx.snapshot(d.as_ref()).unwrap_or_else(|_| json!({ "items": [] }));
    let n = s["items"].as_array().map_or(0, Vec::len);
    {
        let mut pg = bx.page.lock().unwrap();
        pg.url = [r.get("url"), s.get("url")].into_iter().find(|v| js::truthy(*v)).map(|v| js::string(v)).unwrap_or_else(|| url.clone());
        pg.title = [r.get("title"), s.get("title")].into_iter().find(|v| js::truthy(*v)).map(|v| js::string(v)).unwrap_or_default();
    }
    let at = bx.page.lock().unwrap().url.clone();
    bx.log(&format!("browser: opened {at} ({})", bx.page.lock().unwrap().title));
    Ok(format!("Opened {}: {at}. {n} thing{} on it can be used. Call browser_read to read the page and get their numbers.", bx.where_(), if n == 1 { "" } else { "s" }))
}

/// browser_read.
pub fn read_run(bx: &Bx, args: &Value, emit: &dyn Fn(Value)) -> Result<String, String> {
    bx.off()?;
    let d = bx.drv()?;
    let s = bx.snapshot(d.as_ref())?;
    let items: Vec<Value> = s["items"].as_array().cloned().unwrap_or_default().into_iter().take(MAX_ITEMS).collect();
    let type_here: Vec<&Value> = items.iter().filter(|x| js::truthy(x.get("typable")) && x["password"] != true && x["file"] != true).collect();
    let url = bx.page.lock().unwrap().url.clone();
    bx.log(&format!("browser: read {url} ({} things)", items.len()));
    let mut pic = String::new();
    if js::truthy(args.get("picture")) || js::truthy(args.get("ask")) {
        let file = Some(bx.picture(d.as_ref(), emit)?);
        if js::truthy(args.get("picture")) {
            pic.push_str("\nA picture of the page is in the chat.");
        }
        if js::truthy(args.get("ask")) {
            pic.push('\n');
            pic.push_str(&super::eyes::check(bx.cfg, &eyes_why(bx.cfg), bx.look, file.as_deref(), "", &js::string(args.get("ask"))));
        }
    }
    let text = super::jsre::replace(r"\n{3,}", "g", &js::string_or_empty(s.get("text")), "\n\n");
    let text = super::web::piece_of(&text, args.get("part"), args.get("find"), MAX_PAGE, "browser_read again with");
    let head = if type_here.is_empty() {
        "Nothing on this page takes typing.".to_string()
    } else {
        let list: Vec<String> = type_here.iter().take(5).map(|x| format!("{} ({} \"{}\"{})", js::string(x.get("n")), js::string_or_empty(x.get("role")), js::slice(&js::string_or_empty(x.get("name")), 50), if js::truthy(x.get("search")) { ", a search box" } else { "" })).collect();
        format!("You can type in: {}. Everything else is for clicking or reading.", list.join("; "))
    };
    let lines: Vec<String> = items.iter().map(item_line).collect();
    Ok(format!(
        "Page: {}\n{url}\n{head}\nThings you can use (call browser_act with the number):\n{}{pic}\n\nPage text:\n{text}",
        bx.where_(),
        if lines.is_empty() { "(nothing to click or type in)".to_string() } else { lines.join("\n") }
    ))
}

const ACTIONS: &[&str] = &["click", "type", "keys", "scroll", "back", "select"];

fn args_key(args: &Value) -> String {
    args.to_string()
}

/// browser_act's check: the card, with what is picked kept for the run.
pub fn act_check(bx: &Bx, args: &Value) -> Result<Check, String> {
    bx.off()?;
    bx.way.found()?;
    let action = js::string_or_empty(args.get("action"));
    if !ACTIONS.contains(&action.as_str()) {
        return Err("The action should be click, type, keys, scroll, back or select.".into());
    }
    let host = host_of(&bx.page.lock().unwrap().url);
    let needs_item = ["click", "type", "select"].contains(&action.as_str()) || (action == "keys" && args.get("n").is_some_and(|v| !v.is_null()));
    let mut item = if needs_item { Some(bx.find_item(args.get("n"))?) } else { None };
    let mut key = String::new();
    let what = match action.as_str() {
        "click" => {
            let it = item.as_ref().unwrap();
            if js::truthy(it.get("disabled")) {
                return Err(format!("{} is greyed out.", describe(it)));
            }
            format!("Click {}", describe(it))
        }
        "type" => {
            let it = item.as_ref().unwrap();
            if !js::truthy(it.get("typable")) {
                return Err(format!("{} doesn't take typing. Pick one marked \"you can type here\".", describe(it)));
            }
            let t = args.get("text").filter(|v| !v.is_null());
            if t.is_none() || js::len16(&js::string(t)) > 4000 {
                return Err("Say the text to type (at most 4000 characters).".into());
            }
            let said = js::string(t);
            format!("Type into {}: \"{}{}\"", describe(it), js::slice(&said, 200), if js::len16(&said) > 200 { "..." } else { "" })
        }
        "keys" => {
            key = key_for(&js::string_or_empty(args.get("keys")))?;
            let w = format!("Press {}{}", tpl(args.get("keys")), item.as_ref().map(|it| format!(" in {}", describe(it))).unwrap_or_default());
            item = Some(match item {
                Some(mut it) => {
                    it["key"] = json!(key);
                    it
                }
                None => json!({ "key": key, "search": true }),
            });
            w
        }
        "select" => {
            let it = item.as_ref().unwrap();
            if !it["options"].as_array().is_some_and(|o| !o.is_empty()) {
                return Err(format!("{} isn't a select box.", describe(it)));
            }
            if !js::truthy(args.get("option")) {
                return Err("Say which option to pick.".into());
            }
            format!("Pick \"{}\" in {}", js::slice(&js::string(args.get("option")), 60), describe(it))
        }
        "scroll" => format!("Scroll {}", if args["direction"] == "up" { "up" } else { "down" }),
        _ => "Go back one page".into(),
    };
    let b = browser_block(bx.cfg, &action, item.as_ref().unwrap_or(&json!({})), &host);
    if !b.is_empty() {
        return Err(b);
    }
    if ["click", "type", "keys", "select"].contains(&action.as_str()) {
        if let Ok(d) = bx.drv() {
            if bx.on_robot_check(d.as_ref()) {
                return Err(ROBOT_CHECK_LINE.into());
            }
        }
    }
    bx.page.lock().unwrap().pending = Some((args_key(args), item, key, what.clone()));
    Ok(Check { text: format!("{what} on {}. Nothing else happens on the page.", bx.where_()), extra: json!({ "command": what, "cwd": format!("Bob's browser, {host}"), "button": "Do it", "hand": true }) })
}

/// browser_act.
pub fn act_run(bx: &Bx, args: &Value) -> Result<String, String> {
    bx.off()?;
    let action = js::string_or_empty(args.get("action"));
    let pending = bx.page.lock().unwrap().pending.take().filter(|p| p.0 == args_key(args));
    let (item, key, what) = match pending {
        Some((_, item, key, what)) => (item, key, what),
        None => {
            let needs_item = ["click", "type", "select"].contains(&action.as_str()) || (action == "keys" && args.get("n").is_some_and(|v| !v.is_null()));
            let item = if needs_item { Some(bx.find_item(args.get("n"))?) } else { None };
            let key = if action == "keys" { key_for(&js::string_or_empty(args.get("keys")))? } else { String::new() };
            (item, key, action.clone())
        }
    };
    let d = bx.drv()?;
    // Checked again right before acting (the card may have waited a while).
    let host = host_of(&bx.page.lock().unwrap().url);
    let mut check = item.clone().unwrap_or_else(|| json!({ "key": key, "search": true }));
    check["key"] = json!(key);
    let b = browser_block(bx.cfg, &action, &check, &host);
    if !b.is_empty() {
        return Err(b);
    }
    if ["click", "type", "keys", "select"].contains(&action.as_str()) && bx.on_robot_check(d.as_ref()) {
        return Err(ROBOT_CHECK_LINE.into());
    }
    let a = Act {
        action: action.clone(),
        n: item.as_ref().and_then(|it| it.get("n")).map(|v| js::number(Some(v)) as i64),
        text: if action == "type" { args.get("text").filter(|v| !v.is_null()).map(|v| js::string(Some(v))).unwrap_or_default() } else { String::new() },
        key: key.clone(),
        option: if action == "select" { js::string_or_empty(args.get("option")) } else { String::new() },
        direction: if args["direction"] == "up" { "up".into() } else { "down".into() },
    };
    let r = d.act(&a, bx.stop);
    if bx.stopped() {
        return Err("Stopped.".into());
    }
    let r = r.map_err(|e| {
        bx.log(&format!("browser: {what} failed: {e}"));
        format!("{e} (That is the real reason, from the browser. Tell {} plainly; nothing else was done.)", bx.who())
    })?;
    {
        let mut p = bx.page.lock().unwrap();
        if js::truthy(r.get("url")) {
            p.url = js::string(r.get("url"));
        }
        if js::truthy(r.get("title")) {
            p.title = js::string(r.get("title"));
        }
    }
    let did = if js::truthy(r.get("did")) { js::string(r.get("did")) } else { what.clone() };
    let url = bx.page.lock().unwrap().url.clone();
    bx.log(&format!("browser: {what}: {} (now {url})", if js::truthy(r.get("did")) { did.clone() } else { "done".into() }));
    let eyes = if js::truthy(args.get("expect")) {
        // Bob's picture(null): taken for the look only, not shown in the chat.
        let why = eyes_why(bx.cfg);
        let file = if why.is_empty() { bx.picture(d.as_ref(), &|_| {}).ok() } else { None };
        format!("\n{}", super::eyes::check(bx.cfg, &why, bx.look, file.as_deref(), &js::string(args.get("expect")), ""))
    } else {
        String::new()
    };
    Ok(format!("Done: {did}. Now at {}: {url}.{eyes}\nCall browser_read before the next step if the page may have changed.", bx.where_()))
}

// ---------------------------------------------------------------- the real browser

/// Microsoft Edge, Google Chrome or Chromium on this computer, looked for in the usual places (no setting).
pub fn find_browser(m: &crate::Machine) -> Option<PathBuf> {
    let os = m.os();
    let env = |k: &str| m.env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut c: Vec<PathBuf> = Vec::new();
    match os {
        "win" => {
            for base in [env("ProgramFiles(x86)"), env("ProgramFiles"), env("LOCALAPPDATA")].into_iter().flatten() {
                c.push(base.join(r"Microsoft\Edge\Application\msedge.exe"));
            }
            for base in [env("ProgramFiles"), env("ProgramFiles(x86)"), env("LOCALAPPDATA")].into_iter().flatten() {
                c.push(base.join(r"Google\Chrome\Application\chrome.exe"));
                c.push(base.join(r"Chromium\Application\chrome.exe"));
            }
        }
        "mac" => {
            let apps = [("Google Chrome", "Google Chrome"), ("Chromium", "Chromium"), ("Microsoft Edge", "Microsoft Edge")];
            for root in [Some(PathBuf::from("/Applications")), Some(m.home_dir.join("Applications"))].into_iter().flatten() {
                for (app, exe) in apps {
                    c.push(root.join(format!("{app}.app")).join("Contents/MacOS").join(exe));
                }
            }
        }
        _ => {
            let names = ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "microsoft-edge", "microsoft-edge-stable"];
            let path = m.env("PATH").unwrap_or("");
            for n in names {
                for dir in path.split(':').filter(|d| !d.is_empty()) {
                    c.push(Path::new(dir).join(n));
                }
            }
            for n in names {
                c.push(Path::new("/usr/bin").join(n));
            }
            c.extend(["/snap/bin/chromium", "/opt/google/chrome/chrome", "/opt/microsoft/msedge/msedge"].map(PathBuf::from));
        }
    }
    c.into_iter().find(|p| (m.outside_exists)(p))
}

/// The browser started now, process-wide (one window, as Bob had one).
struct Running {
    driver: Arc<super::browser_cdp::Chrome>,
    key: String,
    used: Instant,
    /// Whether the Hand is still on (the settings read again), for the idle watch.
    still_on: Arc<dyn Fn() -> bool + Send + Sync>,
}

fn running() -> &'static Mutex<Option<Running>> {
    static R: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// Stops the browser, if one runs (POST /api/stop, the Hand off, the idle watch).
pub fn close_browser() {
    let r = running().lock().unwrap().take();
    if let Some(r) = r {
        r.driver.close();
        *page().lock().unwrap() = Page::default();
    }
}

/// Closes the browser after IDLE unused, when the Hand goes off, or when the browser was closed by hand.
fn ensure_watch() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(5));
            let r = running().lock().unwrap().as_ref().map(|r| (r.used.elapsed() >= IDLE || !r.driver.is_open(), r.still_on.clone()));
            if let Some((gone, still_on)) = r {
                if gone || !still_on() {
                    close_browser();
                }
            }
        });
    });
}

/// The real browser: found on the computer, started with its own profile in the data folder.
pub struct Real {
    pub machine: Option<crate::Machine>,
    pub data_dir: PathBuf,
    pub cfg: Value,
    pub still_on: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Real {
    fn env(&self, key: &str) -> Option<&String> {
        self.machine.as_ref().and_then(|m| m.env.get(key))
    }
    /// The browser: TRIAL_BROWSER names one in full for a lesson run (trial.rs), else the usual places.
    fn exe(&self) -> Option<PathBuf> {
        self.env("TRIAL_BROWSER").filter(|p| !p.is_empty()).map(PathBuf::from).or_else(|| self.machine.as_ref().and_then(find_browser))
    }
    /// TRIAL_BROWSER_ARGS: a lesson run's extra browser switches, split on |. Set, the browser runs with no window.
    fn trial_args(&self) -> Option<Vec<String>> {
        self.env("TRIAL_BROWSER_ARGS").map(|a| a.split('|').filter(|x| !x.is_empty()).map(str::to_string).collect())
    }
}

impl Way for Real {
    fn found(&self) -> Result<(), String> {
        self.exe().map(|_| ()).ok_or_else(|| NO_BROWSER.to_string())
    }
    fn start(&self, route: &str, private: bool) -> Result<Arc<dyn Driver>, String> {
        let exe = self.exe().ok_or_else(|| NO_BROWSER.to_string())?;
        let key = format!("{route}|{private}");
        {
            let mut r = running().lock().unwrap();
            if let Some(x) = r.as_mut() {
                if x.key == key && x.driver.is_open() {
                    x.used = Instant::now();
                    return Ok(x.driver.clone());
                }
            }
        }
        // The Private web route changed (or the browser was closed): a fresh browser.
        close_browser();
        let cfg = self.cfg.clone();
        let launch = super::browser_cdp::Launch {
            exe,
            profile: self.data_dir.join("browser-profile"),
            headless: self.trial_args().is_some(),
            proxy: route.to_string(),
            private: private || !route.is_empty(),
            extra: self.trial_args().unwrap_or_default(),
            nav_ok: Arc::new(move |u: &str| nav_ok(&cfg, u)),
        };
        let d = Arc::new(super::browser_cdp::Chrome::start(&launch)?);
        *running().lock().unwrap() = Some(Running { driver: d.clone(), key, used: Instant::now(), still_on: self.still_on.clone() });
        ensure_watch();
        Ok(d)
    }
    fn current(&self) -> Option<Arc<dyn Driver>> {
        let mut r = running().lock().unwrap();
        r.as_mut().map(|x| {
            x.used = Instant::now();
            x.driver.clone() as Arc<dyn Driver>
        })
    }
    fn close(&self) {
        close_browser();
    }
}

fn os_of(env: &Env) -> &'static str {
    match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    }
}

fn real(env: &Env) -> Real {
    let (home, machine) = (env.home.clone(), env.machine.clone());
    let os = os_of(env);
    let still_on: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || match &machine {
        Some(m) => crate::hands::hand_on(&crate::config::load(&home, m), "browser", os),
        None => true,
    });
    Real { machine: env.machine.clone(), data_dir: env.home.data_dir.clone(), cfg: env.cfg.clone(), still_on }
}

fn out_dir(env: &Env) -> PathBuf {
    let painter = js::string_or_empty(env.cfg.get("painterDir"));
    if painter.is_empty() { env.home.data_dir.clone() } else { PathBuf::from(painter) }
}

/// The checks for the chat (live.rs tool_now), on the real browser.
pub fn check(env: &Env, name: &str, args: &Value, stop: &AtomicBool, now: i64) -> Built<Result<Check, String>> {
    let way = real(env);
    let bx = Bx { cfg: &env.cfg, os: os_of(env), way: &way, page: page(), stop, out_dir: out_dir(env), now, look: None };
    Ok(if name == "browser_open" { open_check(&bx, args) } else { act_check(&bx, args) })
}

/// The three tools for the chat (live.rs tool_now), on the real browser. `emit` gets the picture event.
pub fn run(env: &Env, name: &str, args: &Value, stop: &AtomicBool, now: i64, emit: &dyn Fn(Value), look: Option<super::eyes::Look>) -> Built<Result<String, String>> {
    let way = real(env);
    let bx = Bx { cfg: &env.cfg, os: os_of(env), way: &way, page: page(), stop, out_dir: out_dir(env), now, look };
    Ok(match name {
        "browser_open" => open_run(&bx, args),
        "browser_read" => read_run(&bx, args, emit),
        _ => act_run(&bx, args),
    })
}

// ---------------------------------------------------------------- No internet (no-internet.js), the parts used here

/// no-internet.js blocks and blockedLine: the pure rules for one site.
pub mod no_internet {
    use crate::js;
    use serde_json::Value;

    fn norm(host: &str) -> String {
        let h = host.to_lowercase();
        let h = h.strip_prefix('[').unwrap_or(&h);
        let h = h.strip_suffix(']').unwrap_or(h);
        h.strip_suffix('.').unwrap_or(h).to_string()
    }

    /// cleanSite: "https://Www.Example.com:8443/path" -> "www.example.com"; "" for anything that isn't a site.
    pub fn clean_site(s: &str) -> String {
        let mut h = js::trim(s).to_lowercase();
        if h.is_empty() {
            return h;
        }
        h = super::super::jsre::replace(r"^[a-z][a-z0-9+.-]*:\/\/", "", &h, "");
        h = super::super::jsre::replace(r"[/?#].*$", "", &h, "");
        h = super::super::jsre::replace(r"^\*\.", "", &h, "");
        h = super::super::jsre::replace(r"\.$", "", &h, "");
        if h.starts_with('[') {
            h = super::super::jsre::replace(r"^\[([^\]]+)\].*$", "", &h, "$1");
        } else if h.matches(':').count() == 1 {
            h = super::super::jsre::replace(r":\d+$", "", &h, "");
        }
        if super::super::jsre::test(r"^[a-z0-9.-]{1,253}$", "", &h) || super::super::jsre::test(r"^[0-9a-f:.]{2,45}$", "", &h) { h } else { String::new() }
    }

    fn t(src: &str, flags: &str, h: &str) -> bool {
        super::super::jsre::test(src, flags, h)
    }
    fn is_loopback(h: &str) -> bool {
        t(r"^(localhost|127(?:\.\d{1,3}){3}|::1|0\.0\.0\.0|::ffff:127(?:\.\d{1,3}){3})$", "i", h)
    }
    fn is_bob_net(h: &str) -> bool {
        t(r"^100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3}$", "", h) || t("^fd7a:115c:a1e0:", "i", h) || h.ends_with(".ts.net")
    }
    fn is_home(h: &str) -> bool {
        t(r"^(10\.\d{1,3}|192\.168|172\.(1[6-9]|2\d|3[01])|169\.254)\.\d{1,3}\.\d{1,3}$", "", h)
            || t("^(f[cd][0-9a-f]{2}|fe[89ab][0-9a-f]):", "i", h)
            || (!is_bob_net(h) && t(r"(^|\.)(local|lan|home\.arpa|internal)$|^[a-z0-9-]+$", "i", h) && !t(r"^\d+$", "", h))
    }

    /// blocks: true when No internet is on and the site isn't this computer, the home network or the list.
    pub fn blocks(host: &str, cfg: &Value) -> bool {
        let h = norm(host);
        if is_loopback(&h) {
            return false;
        }
        let v = cfg.get("noInternet").cloned().unwrap_or(Value::Null);
        if v["on"] != true {
            return false;
        }
        if h.is_empty() {
            return true;
        }
        if is_bob_net(&h) {
            return v["bobNet"] == false;
        }
        if is_home(&h) {
            return v["home"] == false;
        }
        let allow: Vec<String> = v["allow"].as_array().into_iter().flatten().map(|a| clean_site(&js::string_or_empty(Some(a)))).filter(|a| !a.is_empty()).collect();
        !allow.iter().any(|a| h == *a || h.ends_with(&format!(".{a}")))
    }

    /// blockedLine: what a tool is told when No internet stopped it. Names the site only.
    pub fn blocked_line(host: &str) -> String {
        let h = norm(host);
        format!("Not connected: No internet is on, and {} isn't on the allowed list (Settings, Online services, No internet).", if h.is_empty() { "that site".into() } else { h })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn cfg() -> Value {
        json!({ "userName": "Sam", "port": 7777, "hands": { "enabled": true, "browser": { "on": true } } })
    }

    #[test]
    fn url_problem_keeps_to_web_pages_and_never_the_brains_own() {
        let c = cfg();
        assert_eq!(url_problem(&c, "https://example.com/page"), "");
        assert_eq!(url_problem(&c, "http://localhost:8080/"), "");
        assert_eq!(url_problem(&c, "example.com"), "\"example.com\" isn't a web address. Give a full address like https://example.com.");
        assert_eq!(url_problem(&c, "file:///etc/passwd"), "Bob's browser only opens http and https pages, not file addresses.");
        assert_eq!(url_problem(&c, "javascript:alert(1)"), "Bob's browser only opens http and https pages, not javascript addresses.");
        assert_eq!(url_problem(&c, "chrome://settings"), "Bob's browser only opens http and https pages, not chrome addresses.");
        assert_eq!(url_problem(&c, "http://127.0.0.1:7777/api/approve"), "That's Bob's own page. Bob never opens or clicks his own pages.");
        assert_eq!(url_problem(&c, "http://localhost:7777"), "That's Bob's own page. Bob never opens or clicks his own pages.");
        assert_eq!(url_problem(&json!({ "port": 80 }), "http://localhost/"), "That's Bob's own page. Bob never opens or clicks his own pages.");
        let off_net = json!({ "noInternet": { "on": true, "allow": ["wikipedia.org"] } });
        assert_eq!(url_problem(&off_net, "https://en.wikipedia.org/wiki/Cat"), "");
        assert_eq!(url_problem(&off_net, "https://192.168.1.4/"), "");
        assert_eq!(url_problem(&off_net, "https://www.example.com/"), "Not connected: No internet is on, and www.example.com isn't on the allowed list (Settings, Online services, No internet).");
        assert!(nav_ok(&c, "https://example.com") && !nav_ok(&c, "http://127.0.0.1:7777/"));
    }

    #[test]
    fn browser_block_keeps_the_hard_limits() {
        let c = cfg();
        assert_eq!(browser_block(&c, "click", &json!({ "role": "file", "file": true }), ""), "That is a file picker. Bob never uploads or picks files in the browser.");
        assert_eq!(browser_block(&c, "type", &json!({ "role": "field", "password": true, "name": "Password" }), ""), "Bob never types into password fields (\"Never type into password fields\" is on in Settings, Hands).");
        // Send out: only search boxes take typing, Enter only there, and no Send-like button.
        assert_eq!(browser_block(&c, "type", &json!({ "role": "field", "name": "Search", "typable": true }), ""), "");
        assert_eq!(browser_block(&c, "type", &json!({ "role": "field", "name": "", "id": "q" }), ""), "");
        assert_eq!(browser_block(&c, "type", &json!({ "role": "field", "name": "Anything", "search": true }), ""), "");
        assert_eq!(browser_block(&c, "type", &json!({ "role": "field", "name": "Your email" }), ""), "\"Don't send anything out\" is on (Settings, Hands), so Bob only types into search boxes in the browser, and \"Your email\" isn't one.");
        assert_eq!(browser_block(&c, "type", &json!({ "role": "field" }), ""), "\"Don't send anything out\" is on (Settings, Hands), so Bob only types into search boxes in the browser, and \"that field\" isn't one.");
        assert_eq!(browser_block(&c, "keys", &json!({ "role": "field", "name": "Message", "key": "enter" }), ""), "\"Don't send anything out\" is on (Settings, Hands), so Bob only presses Enter in a search box.");
        assert_eq!(browser_block(&c, "keys", &json!({ "key": "enter", "search": true }), ""), "");
        assert_eq!(browser_block(&c, "keys", &json!({ "role": "field", "name": "Message", "key": "tab" }), ""), "");
        assert_eq!(browser_block(&c, "click", &json!({ "role": "submit", "name": "Place order" }), "shop.example"), "\"Don't send anything out\" is on (Settings, Hands), so Bob doesn't press \"Place order\" on shop.example.");
        assert_eq!(browser_block(&c, "click", &json!({ "role": "button", "name": "Send" }), ""), "\"Don't send anything out\" is on (Settings, Hands), so Bob doesn't press \"Send\".");
        assert_eq!(browser_block(&c, "click", &json!({ "role": "link", "name": "Send us a note" }), ""), "", "a link is only a page");
        assert_eq!(browser_block(&c, "click", &json!({ "role": "button", "name": "Sender details" }), ""), "", "whole words only");
        // Switched off: typing and Send are allowed; file pickers and passwords still aren't.
        let mut free = c.clone();
        free["hands"]["limits"] = json!({ "sendOut": false });
        assert_eq!(browser_block(&free, "type", &json!({ "role": "field", "name": "Your email" }), ""), "");
        assert_eq!(browser_block(&free, "click", &json!({ "role": "button", "name": "Send" }), ""), "");
        assert!(!browser_block(&free, "click", &json!({ "file": true }), "").is_empty());
        assert!(!browser_block(&free, "type", &json!({ "password": true }), "").is_empty());
        free["hands"]["limits"]["passwords"] = json!(false);
        assert_eq!(browser_block(&free, "type", &json!({ "password": true }), ""), "");
    }

    #[test]
    fn search_like_reads_name_id_and_placeholder() {
        assert!(search_like(&json!({ "name": "Search the site" })));
        assert!(search_like(&json!({ "id": "q" })));
        assert!(search_like(&json!({ "placeholder": "Look up a word" })));
        assert!(search_like(&json!({ "name": "Keywords" })));
        assert!(!search_like(&json!({ "name": "Researcher name" })));
        assert!(!search_like(&json!({ "name": "First name" })));
    }

    #[test]
    fn key_for_takes_single_keys_only() {
        assert_eq!(key_for("Enter").unwrap(), "enter");
        assert_eq!(key_for("Page Down").unwrap(), "pagedown");
        assert_eq!(key_for("Escape").unwrap(), "esc");
        assert_eq!(key_for("").unwrap_err(), "Say which key (Enter, Tab, Esc, Up, Down, PageDown...).");
        assert_eq!(key_for("Ctrl+A").unwrap_err(), "Bob presses single keys in the browser (Enter, Tab, Esc, arrows), not combinations.");
        assert_eq!(key_for("F5").unwrap_err(), "Bob doesn't press \"F5\" in the browser. Keys: Enter, Tab, Esc, Up, Down, Left, Right, PageUp, PageDown, Home, End, Backspace, Delete, Space.");
    }

    #[test]
    fn item_lines_say_what_each_thing_is() {
        assert_eq!(item_line(&json!({ "n": 1, "role": "link", "name": "About us", "href": "https://example.com/about" })), "1. link \"About us\" -> https://example.com/about");
        assert_eq!(item_line(&json!({ "n": 2, "role": "field", "name": "Search", "typable": true, "search": true, "value": "cats" })), "2. field \"Search\" (search box: you can type here) = \"cats\"");
        assert_eq!(item_line(&json!({ "n": 3, "role": "field", "name": "Password", "typable": true, "password": true })), "3. field \"Password\" (password field: never typed in)");
        assert_eq!(item_line(&json!({ "n": 4, "role": "file", "name": "Upload", "file": true })), "4. file \"Upload\" (file picker: not used)");
        assert_eq!(item_line(&json!({ "n": 5, "role": "checkbox", "name": "Remember me", "checked": false })), "5. checkbox \"Remember me\" (not ticked)");
        assert_eq!(item_line(&json!({ "n": 6, "role": "button", "name": "Go", "disabled": true })), "6. button \"Go\" (greyed out)");
        let opts: Vec<String> = (1..=13).map(|i| format!("O{i}")).collect();
        assert_eq!(item_line(&json!({ "n": 7, "role": "select", "name": "Size", "options": ["S", "M"], "value": "M" })), "7. select \"Size\" = \"M\" options: \"S\", \"M\"");
        assert!(item_line(&json!({ "n": 8, "role": "select", "options": opts })).ends_with("\"O12\"…"));
        assert_eq!(item_line(&json!({ "n": 9, "role": "field", "typable": true })), "9. field (you can type here)");
        assert_eq!(describe(&json!({ "n": 9, "role": "field" })), "field \"#9\"");
    }

    #[test]
    fn summary_prompt_and_groups_follow_node() {
        assert_eq!(summary("browser_open", &json!({ "url": "https://www.example.com/a" })), "browser: open example.com");
        assert_eq!(summary("browser_open", &json!({})), "browser: open the page");
        assert_eq!(summary("browser_read", &json!({ "ask": "Is there a chart?" })), "browser: look at the page");
        assert_eq!(summary("browser_read", &json!({})), "browser: read the page");
        assert_eq!(summary("browser_act", &json!({ "action": "keys", "n": 3, "keys": "Enter" })), "browser: keys #3 Enter");
        assert_eq!(summary("browser_act", &json!({ "action": "scroll" })), "browser: scroll");
        assert_eq!(approval_group("browser_open", &json!({ "url": "https://www.example.com/x" })), "browser-open:example.com");
        let c = cfg();
        assert_eq!(prompt_part(&c, "linux"), " Browser: browser_read, then one browser_act step by number, then read again; pass expect on steps that change the page, and read again when the check says no. While \"Don't send anything out\" is on you type only into search boxes and never press Send, Post, Submit, Buy or Upload.");
        assert_eq!(prompt_part(&json!({}), "linux"), "");
    }

    #[test]
    fn the_browser_is_found_in_the_usual_places_without_a_setting() {
        let mut m = crate::Machine::test();
        assert_eq!(find_browser(&m), None, "a test computer has none");
        m.env.insert("PATH".into(), "/nowhere:/usr/local/bin".into());
        m.outside_exists = |p| p == Path::new("/usr/local/bin/google-chrome");
        assert_eq!(find_browser(&m), Some(PathBuf::from("/usr/local/bin/google-chrome")));
        m.outside_exists = |p| p == Path::new("/snap/bin/chromium");
        assert_eq!(find_browser(&m), Some(PathBuf::from("/snap/bin/chromium")));
        m.env.insert("BOB_PLATFORM".into(), "win32".into());
        m.env.insert("ProgramFiles(x86)".into(), r"C:\Program Files (x86)".into());
        m.outside_exists = |p| p.to_string_lossy().ends_with("msedge.exe");
        assert!(find_browser(&m).unwrap().to_string_lossy().ends_with(r"Microsoft\Edge\Application\msedge.exe"));
        m.env.insert("BOB_PLATFORM".into(), "darwin".into());
        m.outside_exists = |p| p == Path::new("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge");
        assert_eq!(find_browser(&m), Some(PathBuf::from("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge")));
    }

    #[test]
    fn eyes_say_why_they_did_not_look() {
        assert!(eyes_why(&cfg()).starts_with("no eyes brain is in its slot"));
        let mut c = cfg();
        c["models"] = json!({ "eyes": "qwen-vl" });
        assert_eq!(eyes_why(&c), "");
        c["hands"]["eyesCheck"] = json!(false);
        assert_eq!(eyes_why(&c), "\"Visual check\" is off in Settings, Hands");
    }

    /// A fake browser: a page of links and fields, and what was done to it.
    struct Fake {
        url: Mutex<String>,
        acts: Mutex<Vec<Act>>,
        html: Mutex<String>,
        open: AtomicBool,
        pictures: AtomicUsize,
    }

    impl Driver for Fake {
        fn open(&self, url: &str, _s: &AtomicBool) -> Result<Value, String> {
            if url.contains("nowhere") {
                return Err("net::ERR_NAME_NOT_RESOLVED".into());
            }
            *self.url.lock().unwrap() = url.to_string();
            Ok(json!({ "url": url, "title": "Example Domain" }))
        }
        fn snapshot(&self, _max: usize) -> Result<Value, String> {
            Ok(json!({ "url": *self.url.lock().unwrap(), "title": "Example Domain", "text": "Example Domain\n\n\n\nThis domain is for examples.", "items": [
                { "n": 1, "role": "link", "name": "More information", "href": "https://www.iana.org/domains/example" },
                { "n": 2, "role": "field", "name": "Search", "typable": true, "search": true },
                { "n": 3, "role": "field", "name": "Email", "typable": true },
                { "n": 4, "role": "submit", "name": "Send" },
                { "n": 5, "role": "field", "name": "Password", "typable": true, "password": true }
            ] }))
        }
        fn act(&self, a: &Act, _s: &AtomicBool) -> Result<Value, String> {
            self.acts.lock().unwrap().push(a.clone());
            if a.action == "click" {
                *self.url.lock().unwrap() = "https://www.iana.org/domains/example".into();
                return Ok(json!({ "did": "clicked \"More information\"", "url": "https://www.iana.org/domains/example", "title": "IANA" }));
            }
            Ok(json!({ "did": format!("{} done", a.action), "url": *self.url.lock().unwrap(), "title": "Example Domain" }))
        }
        fn picture(&self, file: &Path) -> Result<(), String> {
            self.pictures.fetch_add(1, Ordering::SeqCst);
            std::fs::write(file, b"png").map_err(|e| e.to_string())
        }
        fn html(&self) -> Result<String, String> {
            Ok(self.html.lock().unwrap().clone())
        }
        fn close(&self) {
            self.open.store(false, Ordering::SeqCst);
        }
        fn is_open(&self) -> bool {
            self.open.load(Ordering::SeqCst)
        }
    }

    struct FakeWay {
        d: Arc<Fake>,
        started: AtomicBool,
        found: bool,
    }

    impl Way for FakeWay {
        fn found(&self) -> Result<(), String> {
            if self.found { Ok(()) } else { Err(NO_BROWSER.into()) }
        }
        fn start(&self, _r: &str, _p: bool) -> Result<Arc<dyn Driver>, String> {
            self.started.store(true, Ordering::SeqCst);
            self.d.open.store(true, Ordering::SeqCst);
            Ok(self.d.clone())
        }
        fn current(&self) -> Option<Arc<dyn Driver>> {
            self.started.load(Ordering::SeqCst).then(|| self.d.clone() as Arc<dyn Driver>)
        }
        fn close(&self) {
            self.d.close();
            self.started.store(false, Ordering::SeqCst);
        }
    }

    fn fake(found: bool) -> FakeWay {
        FakeWay { d: Arc::new(Fake { url: Mutex::new(String::new()), acts: Mutex::new(Vec::new()), html: Mutex::new(String::new()), open: AtomicBool::new(false), pictures: AtomicUsize::new(0) }), started: AtomicBool::new(false), found }
    }

    #[test]
    fn open_read_act_on_a_fake_browser() {
        let c = cfg();
        let way = fake(true);
        let pg = Mutex::new(Page::default());
        let stop = AtomicBool::new(false);
        let dir = std::env::temp_dir().join(format!("ls-browser-test-{}", std::process::id()));
        let bx = Bx { cfg: &c, os: "linux", way: &way, page: &pg, stop: &stop, out_dir: dir.clone(), now: 1_000, look: None };

        // Before anything is open: reading says so.
        assert_eq!(read_run(&bx, &json!({}), &|_| {}).unwrap_err(), CLOSED);
        let card = open_check(&bx, &json!({ "url": "https://example.com/" })).unwrap();
        assert_eq!(card.text, "Open https://example.com/ in Bob's own browser window.");
        assert_eq!(card.extra, json!({ "command": "Open example.com", "cwd": "Bob's browser", "button": "Open it", "hand": true }));
        assert!(open_check(&bx, &json!({ "url": "http://127.0.0.1:7777/" })).unwrap_err().contains("own page"));
        assert_eq!(open_run(&bx, &json!({ "url": "https://example.com/" })).unwrap(), "Opened \"Example Domain\" (example.com): https://example.com/. 5 things on it can be used. Call browser_read to read the page and get their numbers.");
        assert!(open_run(&bx, &json!({ "url": "https://nowhere.invalid/" })).unwrap_err().starts_with("The page didn't open: net::ERR_NAME_NOT_RESOLVED (That is the real reason. Tell Sam plainly; don't say it opened.)"));

        // Reading: typable fields first, the page text with no runs of blank lines, a picture into the chat.
        let pics = Mutex::new(Vec::new());
        let read = read_run(&bx, &json!({ "picture": true }), &|ev| pics.lock().unwrap().push(ev)).unwrap();
        assert!(read.starts_with("Page: \"Example Domain\" (example.com)\nhttps://example.com/\nYou can type in: 2 (field \"Search\", a search box); 3 (field \"Email\"). Everything else is for clicking or reading.\nThings you can use (call browser_act with the number):\n2. field \"Search\" (search box: you can type here)\n3. field \"Email\" (you can type here)\n1. link"), "{read}");
        assert!(read.contains("\nA picture of the page is in the chat.\n\nPage text:\nExample Domain\n\nThis domain is for examples."), "{read}");
        let ev = pics.lock().unwrap()[0].clone();
        assert_eq!(ev["type"], "image");
        assert_eq!(ev["url"], "/images/browser-1000.png");
        assert!(dir.join("browser-1000.png").exists());
        let asked = read_run(&bx, &json!({ "ask": "Is there a chart?" }), &|_| {}).unwrap();
        assert!(asked.contains("\n(Not checked by eye: no eyes brain is in its slot"), "{asked}");

        // Acting: the card, the hard limits, then the run with what the card showed.
        let c1 = act_check(&bx, &json!({ "action": "type", "n": 2, "text": "cats" })).unwrap();
        assert_eq!(c1.text, "Type into field \"Search\": \"cats\" on \"Example Domain\" (example.com). Nothing else happens on the page.");
        assert_eq!(c1.extra["cwd"], "Bob's browser, example.com");
        assert_eq!(act_run(&bx, &json!({ "action": "type", "n": 2, "text": "cats" })).unwrap(), "Done: type done. Now at \"Example Domain\" (example.com): https://example.com/.\nCall browser_read before the next step if the page may have changed.");
        assert!(act_check(&bx, &json!({ "action": "type", "n": 3, "text": "me@example.com" })).unwrap_err().contains("\"Email\" isn't one"));
        assert!(act_check(&bx, &json!({ "action": "type", "n": 5, "text": "x" })).unwrap_err().starts_with("Bob never types into password fields"));
        assert!(act_check(&bx, &json!({ "action": "click", "n": 4 })).unwrap_err().contains("doesn't press \"Send\" on example.com"));
        assert_eq!(act_check(&bx, &json!({ "action": "click", "n": 9 })).unwrap_err(), "There is no 9 on the page as Bob last read it. Call browser_read to get the current numbers.");
        assert_eq!(act_check(&bx, &json!({ "action": "type", "n": 1, "text": "x" })).unwrap_err(), "link \"More information\" doesn't take typing. Pick one marked \"you can type here\".");
        assert_eq!(act_check(&bx, &json!({ "action": "jump" })).unwrap_err(), "The action should be click, type, keys, scroll, back or select.");
        assert_eq!(act_check(&bx, &json!({ "action": "keys", "keys": "Enter" })).unwrap().text, "Press Enter on \"Example Domain\" (example.com). Nothing else happens on the page.");
        assert!(act_check(&bx, &json!({ "action": "keys", "n": 3, "keys": "Enter" })).unwrap_err().contains("only presses Enter in a search box"));
        // A CAPTCHA on the page: no clicks or typing; scrolling still works.
        *way.d.html.lock().unwrap() = "<html><head><title>Just a moment...</title></head></html>".into();
        assert_eq!(act_check(&bx, &json!({ "action": "click", "n": 1 })).unwrap_err(), ROBOT_CHECK_LINE);
        assert!(act_check(&bx, &json!({ "action": "scroll" })).is_ok());
        way.d.html.lock().unwrap().clear();
        act_check(&bx, &json!({ "action": "click", "n": 1 })).unwrap();
        let clicked = act_run(&bx, &json!({ "action": "click", "n": 1, "expect": "the IANA page" })).unwrap();
        assert_eq!(clicked, "Done: clicked \"More information\". Now at \"IANA\" (iana.org): https://www.iana.org/domains/example.\n(Not checked by eye: no eyes brain is in its slot (Settings, Brains, \"Seeing pictures\"), so Bob can't check his work by looking; Sam can equip a vision brain there.)\nCall browser_read before the next step if the page may have changed.");
        assert_eq!(approval_group("browser_act", &json!({})).starts_with("browser-act:"), true);
        let acts = way.d.acts.lock().unwrap().clone();
        assert_eq!(acts.len(), 2);
        assert_eq!(acts[0], Act { action: "type".into(), n: Some(2), text: "cats".into(), key: String::new(), option: String::new(), direction: "down".into() });
        assert_eq!(acts[1].action, "click");
        assert_eq!(acts[1].n, Some(1));

        // With a vision model picked, the look by eye asks it about a picture of the page (eyes.rs).
        let mut ce = c.clone();
        ce["models"] = json!({ "eyes": "qwen-vl" });
        let look = |q: &str, b: &str| {
            assert_eq!(b, "cG5n");
            Ok::<_, String>(if q.contains("Is this true") { "Yes. The IANA page is showing.".into() } else { "A page with one link.".into() })
        };
        let bxe = Bx { cfg: &ce, os: "linux", way: &way, page: &pg, stop: &stop, out_dir: dir.clone(), now: 2_000, look: Some(&look) };
        let r = act_run(&bxe, &json!({ "action": "scroll", "expect": "the IANA page" })).unwrap();
        assert!(r.contains("\nVisual check: yes, it looks right. The IANA page is showing.\n"), "{r}");
        let r = read_run(&bxe, &json!({ "ask": "What is on the page?" }), &|_| {}).unwrap();
        assert!(r.contains("\nVision model (what it sees in the picture): A page with one link."), "{r}");

        // Stopped while it worked: the browser is closed.
        stop.store(true, Ordering::SeqCst);
        assert_eq!(act_run(&bx, &json!({ "action": "scroll" })).unwrap_err(), "Stopped.");
        assert!(!way.d.is_open());
        stop.store(false, Ordering::SeqCst);

        // The Hand off: refused with the reason, and the browser stops.
        way.start("", false).unwrap();
        let off = json!({ "hands": { "enabled": true, "browser": { "on": false } } });
        let bx2 = Bx { cfg: &off, os: "linux", way: &way, page: &pg, stop: &stop, out_dir: dir.clone(), now: 1, look: None };
        assert!(read_run(&bx2, &json!({}), &|_| {}).is_err());
        assert!(!way.d.is_open());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_browser_on_the_computer_says_so() {
        let c = cfg();
        let way = fake(false);
        let pg = Mutex::new(Page::default());
        let stop = AtomicBool::new(false);
        let bx = Bx { cfg: &c, os: "linux", way: &way, page: &pg, stop: &stop, out_dir: std::env::temp_dir(), now: 1, look: None };
        assert_eq!(read_run(&bx, &json!({}), &|_| {}).unwrap_err(), NO_BROWSER);
        assert_eq!(open_check(&bx, &json!({ "url": "https://example.com" })).err().unwrap(), NO_BROWSER);
        assert_eq!(act_check(&bx, &json!({ "action": "scroll" })).err().unwrap(), NO_BROWSER);
    }

    #[test]
    fn no_internet_rules_match_node() {
        use no_internet::*;
        assert_eq!(clean_site("https://Www.Example.com:8443/path"), "www.example.com");
        assert_eq!(clean_site("*.example.org"), "example.org");
        assert_eq!(clean_site("not a site"), "");
        let c = json!({ "noInternet": { "on": true, "home": false, "allow": ["example.com"] } });
        assert!(!blocks("localhost", &c));
        assert!(!blocks("sub.example.com", &c));
        assert!(blocks("192.168.0.2", &c), "home unticked");
        assert!(blocks("other.org", &c));
        assert!(!blocks("other.org", &json!({})));
    }
}
