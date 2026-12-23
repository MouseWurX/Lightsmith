// The Browser Hand's driver (browser_hand.rs Driver): the computer's own Microsoft Edge, Google Chrome or Chromium,
// driven over the Chrome DevTools Protocol. It takes the place of Bob's Electron window (electron/browser-window.cjs at
// MouseWurX/Bob 4ac3ae6), whose page scripts (the snapshot that numbers links, buttons and fields; where to click;
// focus, value, select and scroll) are used here as written, and whose rules it keeps:
// - its own profile (a throwaway folder in the data folder, removed when the browser stops), never the person's;
// - no downloads (Browser.setDownloadBehavior deny), no pop-ups or new windows (--block-new-web-contents, links that
//   would open a new window open in the same one, and any other page closed at once), no permission prompts
//   (--deny-permission-prompts), no file picker (Page.setInterceptFileChooserDialog), page dialogs dismissed;
// - only http(s) pages, never the brain's own (every page load is checked: Fetch.requestPaused);
// - switches that stop the browser calling home (LAUNCH_SWITCHES), and the DevTools port on 127.0.0.1 only.
//
// The browser stops when `close` is called and when the brain's process ends however it ends: on Mac and Linux a small
// shell watches the brain's end of a pipe and stops the browser when it closes; on Windows the browser is in a job
// object that is killed when the brain's process goes.

use super::browser_hand::{Act, Driver};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// Pictures for the chat are shrunk to this width (browser-window.cjs PICTURE_WIDTH).
const PICTURE_WIDTH: f64 = 1280.0;
/// How long to wait for a page to finish loading after an action (SETTLE_MS).
const SETTLE: Duration = Duration::from_millis(6000);
/// How long to wait for a page opened by address.
const OPEN_WAIT: Duration = Duration::from_secs(30);

/// The switches every start gets: a clean first start, and nothing sent home (sync, background updates and
/// downloads, crash reports, field trials, translation, safe-browsing model downloads, link-audit pings).
pub const LAUNCH_SWITCHES: &[&str] = &[
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-sync",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-default-apps",
    "--disable-domain-reliability",
    "--metrics-recording-only",
    "--disable-breakpad",
    "--disable-crash-reporter",
    "--disable-client-side-phishing-detection",
    "--disable-field-trial-config",
    "--no-pings",
    "--disable-features=Translate,OptimizationHints,MediaRouter,AutofillServerCommunication,CertificateTransparencyComponentUpdater,InterestFeedContentSuggestions",
    "--deny-permission-prompts",
    "--block-new-web-contents",
    "--disable-notifications",
    "--password-store=basic",
    "--use-mock-keychain",
    "--remote-debugging-address=127.0.0.1",
    "--remote-debugging-port=0",
    "--window-size=1100,800",
];

/// How to start the browser.
pub struct Launch {
    pub exe: PathBuf,
    /// The throwaway profile folder (emptied before the start and removed after the stop).
    pub profile: PathBuf,
    /// No window (only the smoke test; the Hand always shows its window).
    pub headless: bool,
    /// Private web's route (a proxy or Tor), "" for none.
    pub proxy: String,
    /// WebRTC keeps to the route (Private web on or a route set).
    pub private: bool,
    /// More switches (the smoke test's --no-sandbox when run as root).
    pub extra: Vec<String>,
    /// Whether a page may load at all (browser_hand.rs nav_ok).
    pub nav_ok: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

/// The whole command line after the program.
pub fn launch_args(l: &Launch) -> Vec<String> {
    let mut a: Vec<String> = vec![format!("--user-data-dir={}", l.profile.display())];
    a.extend(LAUNCH_SWITCHES.iter().map(|s| s.to_string()));
    if !l.proxy.is_empty() {
        a.push(format!("--proxy-server={}", l.proxy));
    }
    if l.private {
        a.push("--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into());
    }
    if l.headless {
        a.push("--headless=new".into());
    }
    a.extend(l.extra.iter().cloned());
    a.push("about:blank".into());
    a
}

// ---------------------------------------------------------------- the page scripts (browser-window.cjs)

/// Runs in the page: numbers everything that can be used and returns it with the page text.
const SNAPSHOT_JS: &str = r#"(() => {
  const max = __MAX__;
  const vis = (el) => { const r = el.getBoundingClientRect(); if (!(r.width > 0 && r.height > 0)) return false; const s = getComputedStyle(el); return s.visibility !== 'hidden' && s.display !== 'none'; };
  const txt = (el) => (el.getAttribute('aria-label') || (el.labels && el.labels[0] && el.labels[0].innerText) || el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('alt') || (el.querySelector && el.querySelector('img[alt]') && el.querySelector('img[alt]').getAttribute('alt')) || el.innerText || el.value || el.getAttribute('name') || '').replace(/\s+/g, ' ').trim().slice(0, 120);
  const sel = 'a[href], button, input, textarea, select, summary, [role=button], [role=link], [role=textbox], [role=searchbox], [role=checkbox], [role=radio], [role=tab], [role=menuitem], [role=option], [role=switch], [contenteditable=true], [contenteditable=""]';
  document.querySelectorAll('[data-ls-n]').forEach((el) => el.removeAttribute('data-ls-n'));
  const items = []; let n = 0;
  for (const el of document.querySelectorAll(sel)) {
    if (items.length >= max) break;
    if (!vis(el)) continue;
    const tag = el.tagName.toLowerCase(), type = (el.getAttribute('type') || '').toLowerCase(), role = el.getAttribute('role') || '';
    if (tag === 'input' && type === 'hidden') continue;
    const it = { n: ++n, role: tag, name: txt(el), id: el.id || '', placeholder: el.getAttribute('placeholder') || '' };
    if (tag === 'a') it.role = 'link';
    else if (tag === 'button' || role === 'button' || (tag === 'input' && ['button', 'submit', 'reset', 'image'].includes(type))) it.role = (tag === 'button' && el.type === 'submit') || type === 'submit' ? 'submit' : 'button';
    else if (tag === 'input' && ['checkbox', 'radio'].includes(type)) { it.role = type; it.checked = el.checked; }
    else if (tag === 'input' && type === 'file') { it.role = 'file'; it.file = true; }
    else if (tag === 'input' || tag === 'textarea' || role === 'textbox' || role === 'searchbox' || el.isContentEditable) { it.role = tag === 'textarea' || el.isContentEditable ? 'text area' : 'field'; it.typable = !el.disabled && !el.readOnly; it.password = type === 'password'; it.search = type === 'search' || role === 'searchbox' || /search|query|find/i.test(it.name + ' ' + it.id + ' ' + (el.getAttribute('name') || '')) || /^q$/i.test(el.getAttribute('name') || el.id || '') || Boolean(el.closest && el.closest('form[role=search], [role=search]')); if (!it.password && el.value) it.value = String(el.value).slice(0, 80); }
    else if (tag === 'select') { it.role = 'select'; it.options = Array.from(el.options).slice(0, 40).map((o) => o.text.trim().slice(0, 60)); const cur = el.options[el.selectedIndex]; if (cur) it.value = cur.text.trim().slice(0, 60); }
    else if (role) it.role = role;
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') it.disabled = true;
    if (tag === 'a') { const h = el.getAttribute('href') || ''; if (h && !/^(javascript|#)/i.test(h)) it.href = el.href.slice(0, 200); }
    if (!it.name && !it.typable && !it.options && it.role !== 'checkbox' && it.role !== 'radio') { n--; continue; }
    el.setAttribute('data-ls-n', String(it.n));
    items.push(it);
  }
  const text = (document.body ? document.body.innerText : '').replace(/\u00a0/g, ' ').slice(0, 60000);
  return { url: location.href, title: document.title, text, items };
})()"#;

const WHERE_JS: &str = r#"(() => { const el = document.querySelector('[data-ls-n="__N__"]'); if (!el) return null; el.scrollIntoView({ block: 'center', inline: 'center' }); const r = el.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, name: (el.getAttribute('aria-label') || el.innerText || el.value || '').replace(/\s+/g, ' ').trim().slice(0, 60) }; })()"#;
const FOCUS_JS: &str = r#"(() => { const el = document.querySelector('[data-ls-n="__N__"]'); if (!el) return false; el.scrollIntoView({ block: 'center' }); el.focus(); __SELECT__ return document.activeElement === el; })()"#;
const SELECT_ALL: &str = "if (el.select) el.select(); else if (el.isContentEditable) { const r = document.createRange(); r.selectNodeContents(el); const s = getSelection(); s.removeAllRanges(); s.addRange(r); }";
const VALUE_JS: &str = r#"(() => { const el = document.querySelector('[data-ls-n="__N__"]'); return el ? String(el.value != null ? el.value : el.innerText || '').slice(0, 200) : ''; })()"#;
const SELECT_JS: &str = r#"(() => { const el = document.querySelector('[data-ls-n="__N__"]'); if (!el || !el.options) return 'That select box is gone.'; const want = __WANT__; const o = Array.from(el.options).find((x) => x.text.trim().toLowerCase() === want) || Array.from(el.options).find((x) => x.text.trim().toLowerCase().includes(want)); if (!o) return 'No option called ' + __OPTION__ + '.'; el.value = o.value; el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true })); return ''; })()"#;
const SCROLL_JS: &str = r#"(() => { window.scrollBy({ top: __SIGN__Math.round(innerHeight * 0.8), behavior: 'instant' }); return Math.round(scrollY); })()"#;
const HTML_JS: &str = r#"document.documentElement ? document.documentElement.outerHTML.slice(0, 400000) : """#;
/// Before every page: a link or script that would open a new window opens in this one (Bob's setWindowOpenHandler).
const SAME_WINDOW_JS: &str = r#"(() => { try { window.open = function (u) { if (u) { try { location.href = new URL(String(u), location.href).href; } catch (e) {} } return null; }; document.addEventListener('click', (e) => { const a = e.target && e.target.closest && e.target.closest('a[target], form[target]'); if (a) a.removeAttribute('target'); }, true); document.addEventListener('submit', (e) => { if (e.target && e.target.removeAttribute) e.target.removeAttribute('target'); }, true); } catch (e) {} })()"#;

/// browser-window.cjs KEYCODES, with what the DevTools Protocol needs for each: (ours, Bob's name, key, code, virtual
/// key code, text it types).
const KEYCODES: &[(&str, &str, &str, &str, i64, &str)] = &[
    ("enter", "Enter", "Enter", "Enter", 13, "\r"),
    ("tab", "Tab", "Tab", "Tab", 9, ""),
    ("esc", "Escape", "Escape", "Escape", 27, ""),
    ("up", "Up", "ArrowUp", "ArrowUp", 38, ""),
    ("down", "Down", "ArrowDown", "ArrowDown", 40, ""),
    ("left", "Left", "ArrowLeft", "ArrowLeft", 37, ""),
    ("right", "Right", "ArrowRight", "ArrowRight", 39, ""),
    ("pageup", "PageUp", "PageUp", "PageUp", 33, ""),
    ("pagedown", "PageDown", "PageDown", "PageDown", 34, ""),
    ("home", "Home", "Home", "Home", 36, ""),
    ("end", "End", "End", "End", 35, ""),
    ("backspace", "Backspace", "Backspace", "Backspace", 8, ""),
    ("delete", "Delete", "Delete", "Delete", 46, ""),
    ("space", "Space", " ", "Space", 32, " "),
];

// ---------------------------------------------------------------- the DevTools connection

type Back = mpsc::Sender<Result<Value, String>>;

/// One WebSocket to the browser, read and written by its own thread, which also answers the browser's events.
struct Cdp {
    tx: Mutex<mpsc::Sender<(Value, Back)>>,
    alive: Arc<AtomicBool>,
}

/// What the connection thread does on its own.
struct Guard {
    nav_ok: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    /// The page the assistant uses: every other page is closed.
    page: Arc<Mutex<String>>,
}

impl Cdp {
    fn connect(ws_url: &str, guard: Guard) -> Result<Cdp, String> {
        let addr = ws_url.trim_start_matches("ws://").split('/').next().unwrap_or("").to_string();
        let stream = TcpStream::connect_timeout(&addr.parse().map_err(|_| format!("a bad browser address: {addr}"))?, Duration::from_secs(5)).map_err(|e| format!("the browser's DevTools port didn't answer: {e}"))?;
        let (mut ws, _) = tungstenite::client::client(ws_url, stream).map_err(|e| format!("the browser's DevTools port refused the connection: {e}"))?;
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(40))).map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel::<(Value, Back)>();
        let alive = Arc::new(AtomicBool::new(true));
        let alive2 = alive.clone();
        std::thread::spawn(move || {
            let mut pending: HashMap<i64, Back> = HashMap::new();
            let mut next: i64 = 0;
            'run: loop {
                loop {
                    match rx.try_recv() {
                        Ok((mut msg, back)) => {
                            next += 1;
                            msg["id"] = json!(next);
                            if ws.send(tungstenite::Message::text(msg.to_string())).is_err() {
                                let _ = back.send(Err("The browser was closed.".into()));
                                break 'run;
                            }
                            pending.insert(next, back);
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            let _ = ws.close(None);
                            break 'run;
                        }
                    }
                }
                match ws.read() {
                    Ok(tungstenite::Message::Text(t)) => {
                        let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                        if let Some(id) = v.get("id").and_then(Value::as_i64) {
                            if let Some(back) = pending.remove(&id) {
                                let r = match v.get("error") {
                                    Some(e) => Err(e.get("message").and_then(Value::as_str).unwrap_or("the browser refused").to_string()),
                                    None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                                };
                                let _ = back.send(r);
                            }
                            continue;
                        }
                        for mut out in on_event(&guard, &v) {
                            next += 1;
                            out["id"] = json!(next);
                            if ws.send(tungstenite::Message::text(out.to_string())).is_err() {
                                break 'run;
                            }
                        }
                    }
                    Ok(tungstenite::Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => break,
                }
            }
            alive2.store(false, Ordering::SeqCst);
            for (_, b) in pending {
                let _ = b.send(Err("The browser was closed.".into()));
            }
        });
        Ok(Cdp { tx: Mutex::new(tx), alive })
    }

    fn call(&self, method: &str, params: Value, session: Option<&str>, wait: Duration) -> Result<Value, String> {
        let mut msg = json!({ "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (btx, brx) = mpsc::channel();
        self.tx.lock().unwrap().send((msg, btx)).map_err(|_| "The browser was closed.".to_string())?;
        match brx.recv_timeout(wait) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(format!("The browser didn't answer {method} in time.")),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("The browser was closed.".into()),
        }
    }
}

/// The browser's events the connection answers by itself: a page load that isn't allowed is stopped, a new page is
/// closed, a dialog is dismissed.
fn on_event(g: &Guard, v: &Value) -> Vec<Value> {
    let method = v["method"].as_str().unwrap_or("");
    let p = &v["params"];
    let session = v.get("sessionId").cloned();
    let with = |mut m: Value| {
        if let Some(s) = &session {
            m["sessionId"] = s.clone();
        }
        m
    };
    match method {
        "Fetch.requestPaused" => {
            let url = p.pointer("/request/url").and_then(Value::as_str).unwrap_or("");
            let id = p["requestId"].clone();
            if (g.nav_ok)(url) {
                vec![with(json!({ "method": "Fetch.continueRequest", "params": { "requestId": id } }))]
            } else {
                vec![with(json!({ "method": "Fetch.failRequest", "params": { "requestId": id, "errorReason": "BlockedByClient" } }))]
            }
        }
        "Target.targetCreated" => {
            let t = &p["targetInfo"];
            let own = g.page.lock().unwrap().clone();
            if t["type"] == "page" && !own.is_empty() && t["targetId"] != own.as_str() {
                vec![json!({ "method": "Target.closeTarget", "params": { "targetId": t["targetId"] } })]
            } else {
                Vec::new()
            }
        }
        "Page.javascriptDialogOpening" => vec![with(json!({ "method": "Page.handleJavaScriptDialog", "params": { "accept": false } }))],
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------- the browser's process

/// The started browser, and how it is stopped even if the brain's process ends first.
struct Proc {
    #[cfg(unix)]
    watch: Child,
    #[cfg(unix)]
    pid: u32,
    #[cfg(windows)]
    child: Child,
    #[cfg(windows)]
    job: Option<win::Job>,
}

#[cfg(unix)]
fn spawn(exe: &Path, args: &[String]) -> Result<Proc, String> {
    // The watch: starts the browser, says its process id, then waits for the brain's end of the pipe to close (a
    // stop, or the brain's process ending however it ends) and stops the browser.
    const WATCH: &str = "\"$0\" \"$@\" >/dev/null 2>&1 </dev/null & pid=$!; echo $pid; read _ignored; kill $pid 2>/dev/null";
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(WATCH).arg(exe).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    crate::no_data_out::apply(&mut c);
    let mut watch = c.spawn().map_err(|e| format!("the browser didn't start ({}): {e}", exe.display()))?;
    let mut line = String::new();
    let _ = BufReader::new(watch.stdout.take().unwrap()).read_line(&mut line);
    let pid: u32 = line.trim().parse().map_err(|_| format!("the browser didn't start ({})", exe.display()))?;
    Ok(Proc { watch, pid })
}

#[cfg(windows)]
fn spawn(exe: &Path, args: &[String]) -> Result<Proc, String> {
    let mut c = Command::new(exe);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::no_data_out::apply(&mut c);
    let child = c.spawn().map_err(|e| format!("the browser didn't start ({}): {e}", exe.display()))?;
    let job = win::Job::kill_on_close(&child);
    Ok(Proc { child, job })
}

impl Proc {
    fn running(&mut self) -> bool {
        #[cfg(unix)]
        {
            // SAFETY: kill with signal 0 only asks whether the process is there.
            unsafe { libc::kill(self.pid as libc::pid_t, 0) == 0 }
        }
        #[cfg(windows)]
        {
            matches!(self.child.try_wait(), Ok(None))
        }
    }
    fn stop(&mut self) {
        #[cfg(unix)]
        {
            drop(self.watch.stdin.take());
            let until = Instant::now() + Duration::from_secs(5);
            while self.running() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            if self.running() {
                // SAFETY: the browser's own process id, which this process started.
                unsafe {
                    libc::kill(self.pid as libc::pid_t, libc::SIGKILL);
                }
            }
            let _ = self.watch.wait();
        }
        #[cfg(windows)]
        {
            let until = Instant::now() + Duration::from_secs(3);
            while self.running() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            drop(self.job.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};

    /// A job object that ends the browser when it is closed, and so when the brain's process ends.
    pub struct Job(HANDLE);
    // SAFETY: a job handle may be used and closed from any thread.
    unsafe impl Send for Job {}

    impl Job {
        pub fn kill_on_close(child: &std::process::Child) -> Option<Job> {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: plain Win32 calls on a handle this function makes and the child's own process handle.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const core::ffi::c_void, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
                AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE);
                Some(Job(job))
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle made in kill_on_close, closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Removes the profile folder, a few times over while the browser lets go of its files.
fn remove_profile(dir: &Path) {
    for _ in 0..20 {
        if !dir.exists() || std::fs::remove_dir_all(dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

// ---------------------------------------------------------------- the driver

/// The computer's own browser, started for the Browser Hand.
pub struct Chrome {
    cdp: Cdp,
    session: String,
    proc: Mutex<Option<Proc>>,
    profile: PathBuf,
    closed: AtomicBool,
    calls: AtomicI64,
}

fn sub(js: &str, n: i64) -> String {
    js.replace("__N__", &n.to_string())
}

impl Chrome {
    /// Starts the browser and connects to its page.
    pub fn start(l: &Launch) -> Result<Chrome, String> {
        remove_profile(&l.profile);
        std::fs::create_dir_all(&l.profile).map_err(|e| format!("the browser's profile folder couldn't be made: {e}"))?;
        let mut proc = spawn(&l.exe, &launch_args(l))?;
        // The browser writes its DevTools port and path into the profile once it listens.
        let file = l.profile.join("DevToolsActivePort");
        let until = Instant::now() + Duration::from_secs(30);
        let ws = loop {
            if let Ok(t) = std::fs::read_to_string(&file) {
                let mut lines = t.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    if port.trim().parse::<u16>().is_ok() && path.starts_with('/') {
                        break format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
                    }
                }
            }
            if !proc.running() || Instant::now() > until {
                proc.stop();
                remove_profile(&l.profile);
                return Err(format!("the browser ({}) didn't start", l.exe.display()));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let page = Arc::new(Mutex::new(String::new()));
        let set_up = || -> Result<(Cdp, String), String> {
            let cdp = Cdp::connect(&ws, Guard { nav_ok: l.nav_ok.clone(), page: page.clone() })?;
            let t = Duration::from_secs(10);
            let targets = cdp.call("Target.getTargets", json!({}), None, t)?;
            let found = targets["targetInfos"].as_array().into_iter().flatten().find(|x| x["type"] == "page").and_then(|x| x["targetId"].as_str()).map(str::to_string);
            let target = match found {
                Some(id) => id,
                None => cdp.call("Target.createTarget", json!({ "url": "about:blank" }), None, t)?["targetId"].as_str().unwrap_or("").to_string(),
            };
            *page.lock().unwrap() = target.clone();
            let session = cdp.call("Target.attachToTarget", json!({ "targetId": target, "flatten": true }), None, t)?["sessionId"].as_str().unwrap_or("").to_string();
            let s = Some(session.as_str());
            cdp.call("Browser.setDownloadBehavior", json!({ "behavior": "deny" }), None, t)?;
            cdp.call("Target.setDiscoverTargets", json!({ "discover": true }), None, t)?;
            cdp.call("Page.enable", json!({}), s, t)?;
            cdp.call("Page.setInterceptFileChooserDialog", json!({ "enabled": true }), s, t)?;
            cdp.call("Page.addScriptToEvaluateOnNewDocument", json!({ "source": SAME_WINDOW_JS }), s, t)?;
            cdp.call("Fetch.enable", json!({ "patterns": [{ "urlPattern": "*", "resourceType": "Document", "requestStage": "Request" }] }), s, t)?;
            Ok((cdp, session))
        };
        match set_up() {
            Ok((cdp, session)) => Ok(Chrome { cdp, session, proc: Mutex::new(Some(proc)), profile: l.profile.clone(), closed: AtomicBool::new(false), calls: AtomicI64::new(0) }),
            Err(e) => {
                proc.stop();
                remove_profile(&l.profile);
                Err(e)
            }
        }
    }

    fn page(&self, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("Bob's browser window is closed. Open a page first (browser_open).".into());
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.cdp.call(method, params, Some(&self.session), wait)
    }

    /// Runs a script in the page and gives back its value.
    fn eval(&self, expr: &str, wait: Duration) -> Result<Value, String> {
        let r = self.page("Runtime.evaluate", json!({ "expression": expr, "returnByValue": true, "awaitPromise": false }), wait)?;
        if let Some(e) = r.get("exceptionDetails") {
            let why = e.pointer("/exception/description").or_else(|| e.get("text")).and_then(Value::as_str).unwrap_or("the page's script failed");
            return Err(why.lines().next().unwrap_or("").to_string());
        }
        Ok(r.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    /// browser-window.cjs settle: a moment, then until the page has loaded (at most `most`), then a moment more.
    fn settle(&self, most: Duration, stop: &AtomicBool) {
        std::thread::sleep(Duration::from_millis(250));
        let until = Instant::now() + most;
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            match self.eval("document.readyState", Duration::from_secs(1)) {
                Ok(v) if v == "complete" => break,
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    fn here(&self) -> Value {
        self.eval("({ url: location.href, title: document.title })", Duration::from_secs(5)).unwrap_or_else(|_| json!({ "url": "", "title": "" }))
    }

    fn key(&self, k: &(&str, &str, &str, &str, i64, &str)) -> Result<(), String> {
        let t = Duration::from_secs(5);
        let mut down = json!({ "type": "keyDown", "key": k.2, "code": k.3, "windowsVirtualKeyCode": k.4, "nativeVirtualKeyCode": k.4 });
        if !k.5.is_empty() {
            down["text"] = json!(k.5);
            down["unmodifiedText"] = json!(k.5);
        }
        self.page("Input.dispatchKeyEvent", down, t)?;
        self.page("Input.dispatchKeyEvent", json!({ "type": "keyUp", "key": k.2, "code": k.3, "windowsVirtualKeyCode": k.4, "nativeVirtualKeyCode": k.4 }), t)?;
        Ok(())
    }
}

impl Driver for Chrome {
    fn open(&self, url: &str, stop: &AtomicBool) -> Result<Value, String> {
        let _ = self.page("Page.bringToFront", json!({}), Duration::from_secs(5));
        let r = self.page("Page.navigate", json!({ "url": url }), OPEN_WAIT)?;
        if let Some(e) = r.get("errorText").and_then(Value::as_str).filter(|e| !e.is_empty()) {
            // ERR_ABORTED is what the browser says when the page itself moved on (a redirect); the page still loads.
            if !e.contains("ERR_ABORTED") {
                return Err(if e.contains("ERR_BLOCKED_BY_CLIENT") { "Only http and https pages, and never Bob's own pages.".into() } else { e.to_string() });
            }
        }
        self.settle(Duration::from_secs(20), stop);
        Ok(self.here())
    }

    fn snapshot(&self, max: usize) -> Result<Value, String> {
        let s = self.eval(&SNAPSHOT_JS.replace("__MAX__", &max.to_string()), Duration::from_secs(15))?;
        Ok(if s.is_object() { s } else { let mut h = self.here(); h["text"] = json!(""); h["items"] = json!([]); h })
    }

    fn act(&self, a: &Act, stop: &AtomicBool) -> Result<Value, String> {
        let t = Duration::from_secs(10);
        let n = a.n.unwrap_or(0);
        let did = match a.action.as_str() {
            "click" => {
                let at = self.eval(&sub(WHERE_JS, n), t)?;
                if !at.is_object() {
                    return Err("That thing is no longer on the page. Read the page again.".into());
                }
                std::thread::sleep(Duration::from_millis(80));
                let (x, y) = (at["x"].as_f64().unwrap_or(0.0).round(), at["y"].as_f64().unwrap_or(0.0).round());
                self.page("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y }), t)?;
                self.page("Input.dispatchMouseEvent", json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1 }), t)?;
                self.page("Input.dispatchMouseEvent", json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1 }), t)?;
                let name = at["name"].as_str().filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("#{n}"));
                format!("clicked \"{name}\"")
            }
            "type" => {
                let ok = self.eval(&sub(FOCUS_JS, n).replace("__SELECT__", SELECT_ALL), t)?;
                if ok != true {
                    return Err("The page wouldn't put the cursor in that field, so nothing was typed.".into());
                }
                self.page("Input.insertText", json!({ "text": a.text }), t)?;
                std::thread::sleep(Duration::from_millis(120));
                let now = super::super::js::string_or_empty(Some(&self.eval(&sub(VALUE_JS, n), t)?));
                let head: String = a.text.chars().take(50).collect();
                if now.contains(&head) {
                    format!("typed into #{n}, and checked it is there")
                } else {
                    format!("typed into #{n} (the field now shows: \"{}\")", now.chars().take(80).collect::<String>())
                }
            }
            "keys" => {
                let k = KEYCODES.iter().find(|k| k.0 == a.key.to_lowercase()).ok_or_else(|| format!("Bob doesn't press \"{}\" in the browser.", a.key))?;
                if a.n.is_some() {
                    self.eval(&sub(FOCUS_JS, n).replace("__SELECT__", ""), t)?;
                }
                self.key(k)?;
                format!("pressed {}", k.1)
            }
            "select" => {
                let want = serde_json::to_string(&a.option.to_lowercase()).unwrap_or_default();
                let opt = serde_json::to_string(&a.option).unwrap_or_default();
                let problem = self.eval(&sub(SELECT_JS, n).replace("__WANT__", &want).replace("__OPTION__", &opt), t)?;
                if problem.as_str().is_some_and(|p| !p.is_empty()) {
                    return Err(problem.as_str().unwrap().to_string());
                }
                format!("picked \"{}\" in #{n}", a.option)
            }
            "scroll" => {
                let y = self.eval(&SCROLL_JS.replace("__SIGN__", if a.direction == "up" { "-" } else { "" }), t)?;
                format!("scrolled {} (now {} px down the page)", a.direction, super::super::js::string(Some(&y)))
            }
            "back" => {
                let h = self.page("Page.getNavigationHistory", json!({}), t)?;
                let i = h["currentIndex"].as_i64().unwrap_or(0);
                let Some(entry) = (i > 0).then(|| h["entries"].get((i - 1) as usize)).flatten() else {
                    return Err("There is no earlier page to go back to.".into());
                };
                self.page("Page.navigateToHistoryEntry", json!({ "entryId": entry["id"] }), t)?;
                "went back".into()
            }
            _ => return Err("Unknown action.".into()),
        };
        self.settle(SETTLE, stop);
        let mut r = self.here();
        r["did"] = json!(did);
        Ok(r)
    }

    fn picture(&self, file: &Path) -> Result<(), String> {
        let t = Duration::from_secs(20);
        let m = self.page("Page.getLayoutMetrics", json!({}), t).unwrap_or(Value::Null);
        let vp = m.get("cssVisualViewport").or_else(|| m.get("visualViewport")).cloned().unwrap_or(Value::Null);
        let (w, h) = (vp["clientWidth"].as_f64().unwrap_or(0.0), vp["clientHeight"].as_f64().unwrap_or(0.0));
        let mut params = json!({ "format": "png" });
        if w > PICTURE_WIDTH && h > 0.0 {
            params["clip"] = json!({ "x": vp["pageX"].as_f64().unwrap_or(0.0), "y": vp["pageY"].as_f64().unwrap_or(0.0), "width": w, "height": h, "scale": PICTURE_WIDTH / w });
        }
        let r = self.page("Page.captureScreenshot", params, t)?;
        let bytes = crate::crypto::base64_decode(r["data"].as_str().unwrap_or(""));
        if bytes.is_empty() {
            return Err("The browser gave no picture of the page.".into());
        }
        std::fs::write(file, bytes).map_err(|e| format!("The picture couldn't be saved: {e}"))
    }

    fn html(&self) -> Result<String, String> {
        Ok(super::super::js::string_or_empty(Some(&self.eval(HTML_JS, Duration::from_secs(10))?)))
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.cdp.call("Browser.close", json!({}), None, Duration::from_secs(2));
        if let Some(mut p) = self.proc.lock().unwrap().take() {
            p.stop();
        }
        remove_profile(&self.profile);
    }

    fn is_open(&self) -> bool {
        !self.closed.load(Ordering::SeqCst) && self.cdp.alive.load(Ordering::SeqCst)
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_starts_with_its_own_profile_and_nothing_sent_home() {
        let l = Launch { exe: PathBuf::from("browser"), profile: PathBuf::from("data/browser-profile"), headless: false, proxy: String::new(), private: false, extra: Vec::new(), nav_ok: Arc::new(|_| true) };
        let a = launch_args(&l);
        assert_eq!(a[0], "--user-data-dir=data/browser-profile");
        for s in ["--no-first-run", "--no-default-browser-check", "--disable-sync", "--disable-background-networking", "--disable-component-update", "--disable-default-apps", "--disable-domain-reliability", "--metrics-recording-only", "--remote-debugging-address=127.0.0.1", "--deny-permission-prompts", "--block-new-web-contents"] {
            assert!(a.iter().any(|x| x == s), "{s}");
        }
        assert!(a.iter().any(|x| x.starts_with("--disable-features=Translate,OptimizationHints,MediaRouter")));
        assert!(!a.iter().any(|x| x.starts_with("--headless") || x.starts_with("--proxy-server")), "a visible window, no route");
        assert_eq!(a.last().unwrap(), "about:blank");
        let routed = Launch { proxy: "socks5://127.0.0.1:9050".into(), private: true, ..l };
        let a = launch_args(&routed);
        assert!(a.contains(&"--proxy-server=socks5://127.0.0.1:9050".to_string()) && a.contains(&"--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string()));
    }

    #[test]
    fn events_stop_pages_that_are_not_allowed_close_new_ones_and_dismiss_dialogs() {
        let g = Guard { nav_ok: Arc::new(|u: &str| u.starts_with("https://")), page: Arc::new(Mutex::new("PAGE".into())) };
        let paused = |url: &str| json!({ "method": "Fetch.requestPaused", "sessionId": "S", "params": { "requestId": "r1", "request": { "url": url } } });
        assert_eq!(on_event(&g, &paused("https://example.com/")), vec![json!({ "method": "Fetch.continueRequest", "params": { "requestId": "r1" }, "sessionId": "S" })]);
        assert_eq!(on_event(&g, &paused("http://127.0.0.1:7777/"))[0]["method"], "Fetch.failRequest");
        let made = |id: &str| json!({ "method": "Target.targetCreated", "params": { "targetInfo": { "type": "page", "targetId": id } } });
        assert!(on_event(&g, &made("PAGE")).is_empty());
        assert_eq!(on_event(&g, &made("POPUP")), vec![json!({ "method": "Target.closeTarget", "params": { "targetId": "POPUP" } })]);
        assert_eq!(on_event(&g, &json!({ "method": "Page.javascriptDialogOpening", "sessionId": "S", "params": {} }))[0]["params"]["accept"], false);
    }

    #[test]
    fn every_key_bob_presses_has_its_code() {
        for k in super::super::browser_hand::KEYS.iter().filter(|k| **k != "escape") {
            assert!(KEYCODES.iter().any(|c| c.0 == *k), "{k}");
        }
    }

    /// The real browser on a local page: open, read, type, press Enter, click, scroll, back, a picture, and nothing
    /// left running. Needs Chromium at /opt/pw-browsers/chromium (or LIGHTSMITH_SMOKE_BROWSER); run by hand:
    /// cargo test -p lightsmith-brain --lib browser_cdp -- --ignored
    #[test]
    #[ignore]
    fn smoke_real_chromium_on_a_local_page() {
        use std::io::{Read, Write};
        let exe = std::env::var("LIGHTSMITH_SMOKE_BROWSER").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/opt/pw-browsers/chromium"));
        assert!(exe.exists(), "no browser at {}", exe.display());
        // A tiny web server for two pages.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                let mut s = s;
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let body = if path.starts_with("/next") {
                    format!("<html><head><title>Next page</title></head><body><p>You searched: {}</p><a href=\"/\">Home</a></body></html>", path.split("q=").nth(1).unwrap_or(""))
                } else {
                    "<html><head><title>Smoke home</title></head><body style=\"height:3000px\"><h1>Hello from the smoke test</h1><form action=\"/next\"><input name=\"q\" type=\"search\" placeholder=\"Search\"></form><a href=\"/next?q=link\">Go next</a><input type=\"password\" name=\"pw\"><select name=\"size\"><option>Small</option><option>Large</option></select><button onclick=\"alert('hi')\">Say hi</button></body></html>".to_string()
                };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            }
        });
        let profile = std::env::temp_dir().join(format!("ls-browser-smoke-{}", std::process::id()));
        let mut extra = Vec::new();
        #[cfg(unix)]
        // SAFETY: getuid only reads the process's user id.
        if unsafe { libc::getuid() } == 0 {
            extra.push("--no-sandbox".to_string());
        }
        let l = Launch { exe, profile: profile.clone(), headless: true, proxy: String::new(), private: false, extra, nav_ok: Arc::new(move |u: &str| !u.contains(":7777")) };
        let c = Chrome::start(&l).expect("the browser starts");
        let stop = AtomicBool::new(false);
        let home = format!("http://127.0.0.1:{port}/");
        let r = c.open(&home, &stop).unwrap();
        assert_eq!(r["title"], "Smoke home");
        let s = c.snapshot(150).unwrap();
        assert!(s["text"].as_str().unwrap().contains("Hello from the smoke test"));
        let items = s["items"].as_array().unwrap();
        let field = items.iter().find(|x| x["role"] == "field" && x["search"] == true).expect("the search box").clone();
        assert!(items.iter().any(|x| x["role"] == "link" && x["name"] == "Go next" && x["href"].as_str().unwrap().ends_with("/next?q=link")));
        assert!(items.iter().any(|x| x["password"] == true));
        let select = items.iter().find(|x| x["role"] == "select").unwrap().clone();
        let n = |x: &Value| x["n"].as_i64();
        let act = |action: &str, n: Option<i64>, text: &str, key: &str, option: &str| Act { action: action.into(), n, text: text.into(), key: key.into(), option: option.into(), direction: "down".into() };
        let typed = c.act(&act("type", n(&field), "cats", "", ""), &stop).unwrap();
        assert!(typed["did"].as_str().unwrap().ends_with("and checked it is there"), "{typed}");
        let picked = c.act(&act("select", n(&select), "", "", "large"), &stop).unwrap();
        assert_eq!(picked["did"], format!("picked \"large\" in #{}", n(&select).unwrap()));
        let entered = c.act(&act("keys", n(&field), "", "enter", ""), &stop).unwrap();
        assert_eq!(entered["title"], "Next page", "{entered}");
        assert!(c.snapshot(150).unwrap()["text"].as_str().unwrap().contains("You searched: cats"));
        let back = c.act(&act("back", None, "", "", ""), &stop).unwrap();
        assert_eq!(back["title"], "Smoke home");
        // A dialog doesn't hang the page.
        let s = c.snapshot(150).unwrap();
        let hi = s["items"].as_array().unwrap().iter().find(|x| x["name"] == "Say hi").unwrap().clone();
        c.act(&act("click", n(&hi), "", "", ""), &stop).unwrap();
        let scrolled = c.act(&Act { direction: "down".into(), ..act("scroll", None, "", "", "") }, &stop).unwrap();
        assert!(scrolled["did"].as_str().unwrap().starts_with("scrolled down (now "), "{scrolled}");
        let s = c.snapshot(150).unwrap();
        let link = s["items"].as_array().unwrap().iter().find(|x| x["name"] == "Go next").unwrap().clone();
        let clicked = c.act(&act("click", n(&link), "", "", ""), &stop).unwrap();
        assert_eq!(clicked["did"], "clicked \"Go next\"");
        assert_eq!(clicked["title"], "Next page");
        assert!(c.html().unwrap().contains("You searched"));
        // A page that isn't allowed doesn't load.
        assert_eq!(c.open("http://127.0.0.1:7777/", &stop).unwrap_err(), "Only http and https pages, and never Bob's own pages.");
        let pic = profile.with_extension("png");
        c.picture(&pic).unwrap();
        assert!(std::fs::read(&pic).unwrap().starts_with(b"\x89PNG"));
        let _ = std::fs::remove_file(&pic);
        c.close();
        assert!(!c.is_open());
        assert!(!profile.exists(), "the throwaway profile is gone");
    }
}
