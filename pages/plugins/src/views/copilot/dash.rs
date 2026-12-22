//! TACCO's dashboard on a second screen: a small web page that this computer serves, showing the live readings and
//! the last callouts, with buttons for the game actions voice commands can send.
//!
//! Where it shows ("Dashboard screen", one setting): this computer's second monitor (an Edge app window placed there,
//! Windows), a device you pick from your Tailscale network (the Legion Go, a laptop), or any device on your home
//! network. Only this computer, the picked device, or (for the home network choice) home and Tailscale addresses may
//! connect; nothing is reachable from the internet. Any other computer pairs once with a 6-digit code shown in TACCO
//! and then keeps a random token in a cookie. Pressing a button sends one game action, the same allowed list voice
//! commands use ([`super::command::ACTIONS`]); a reading never sends one (Star Citizen Developer Terms).
//!
//! - [`Board`]: what the page shows, updated by the reading thread whether or not TACCO's page is drawn.
//! - [`Server`]: the web server on its own thread (plain HTTP/1.1 on std's sockets; no new crates).
//! - [`tailscale_devices`]: your Tailscale devices from `tailscale status --json`, read on this computer only.
//! - [`second_monitor`], [`open_on`]: the monitor that isn't the main one, and an app window on it (Windows).
use super::callouts::Callout;
use super::command::ACTIONS;
use super::feed::{to_line, Telemetry};
use super::listen::Game;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The first port tried; the next nine are tried if it is taken.
pub const PORT: u16 = 7841;
/// Callouts kept for the page.
const SAID: usize = 12;
/// Wrong pairing codes in a row before pairing pauses for a minute.
const TRIES: u32 = 5;

/// What the page shows. Cheap to update from the reading thread.
#[derive(Default)]
pub struct Board {
    inner: Mutex<Shown>,
}

#[derive(Default)]
struct Shown {
    seq: u64,
    state: String,
    said: VecDeque<String>,
    link: (String, String),
}

impl Board {
    pub fn new() -> Arc<Board> { Arc::new(Board::default()) }

    /// New readings, and the callouts they made.
    pub fn update(&self, t: u64, s: &Telemetry, said: &[Callout]) {
        let line = to_line(t, s);
        if let Ok(mut b) = self.inner.lock() {
            b.seq += 1;
            b.state = line;
            for c in said {
                b.said.push_front(c.text.clone());
                b.said.truncate(SAID);
            }
        }
    }

    /// The connection to the game: a status word ("ok", "busy", "warn", "off") and a line about it.
    pub fn link(&self, status: &str, text: &str) {
        if let Ok(mut b) = self.inner.lock() {
            b.seq += 1;
            b.link = (status.to_string(), text.to_string());
        }
    }

    /// The page's JSON: {seq, status, link, state, said, actions}.
    pub fn json(&self) -> String {
        let b = self.inner.lock().map(|b| (b.seq, b.state.clone(), b.said.clone(), b.link.clone())).unwrap_or_default();
        let state: serde_json::Value = serde_json::from_str(&b.1).unwrap_or(serde_json::Value::Null);
        let actions: Vec<_> = ACTIONS.iter().map(|(_, id, label)| serde_json::json!({ "id": id, "label": label })).collect();
        serde_json::json!({ "seq": b.0, "status": b.3.0, "link": b.3.1, "state": state, "said": b.2, "actions": actions }).to_string()
    }
}

/// Who may open the dashboard besides this computer.
#[derive(Clone, Debug, PartialEq)]
pub enum Allow {
    /// Only this computer (the second monitor).
    Here,
    /// One device, by its Tailscale address.
    Device(IpAddr),
    /// Any device at home or on your Tailscale network.
    HomeNetwork,
}

/// Home network (10/8, 172.16/12, 192.168/16, IPv6 unique local) or Tailscale (100.64/10, fd7a:115c:a1e0::/48).
pub fn home_or_tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => { let o = v.octets(); v.is_private() || (o[0] == 100 && (64..=127).contains(&o[1])) }
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00 || v.to_ipv4_mapped().is_some_and(|m| home_or_tailscale(IpAddr::V4(m))),
    }
}

/// Whether `peer` may connect at all (before pairing).
pub fn allowed(peer: IpAddr, allow: &Allow) -> bool {
    let peer = match peer { IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(peer), p => p };
    if peer.is_loopback() { return true; }
    match allow {
        Allow::Here => false,
        Allow::Device(ip) => peer == *ip,
        Allow::HomeNetwork => home_or_tailscale(peer),
    }
}

/// The running web server. Dropping it stops it.
pub struct Server {
    pub port: u16,
    /// The pairing code a new device types once.
    pub code: String,
    allow: Arc<Mutex<Allow>>,
    stop: Arc<AtomicBool>,
}

struct Shared {
    board: Arc<Board>,
    game: Mutex<Box<dyn Game>>,
    allow: Arc<Mutex<Allow>>,
    code: String,
    token: String,
    misses: Mutex<(u32, Option<Instant>)>,
}

impl Server {
    /// Listens on every address of this computer (others are refused by [`allowed`]), on [`PORT`] or the next free one.
    pub fn start(board: Arc<Board>, game: impl Game, allow: Allow) -> Result<Server, String> {
        Self::start_on(board, game, allow, PORT, &super::user_cfg::new_passphrase(), &code())
    }

    pub fn start_on(board: Arc<Board>, game: impl Game, allow: Allow, first: u16, token: &str, code: &str) -> Result<Server, String> {
        let (listener, port) = (first..first.saturating_add(10))
            .find_map(|p| TcpListener::bind(("0.0.0.0", p)).ok().map(|l| (l, p)))
            .ok_or_else(|| format!("No free port from {first} to {}.", first.saturating_add(9)))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let allow = Arc::new(Mutex::new(allow));
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            board, game: Mutex::new(Box::new(game)), allow: allow.clone(), code: code.to_string(), token: token.to_string(),
            misses: Mutex::new((0, None)),
        });
        let st = stop.clone();
        std::thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((s, peer)) => {
                        let sh = shared.clone();
                        std::thread::spawn(move || { let _ = serve(s, peer.ip(), &sh); });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(40)),
                }
            }
        });
        Ok(Server { port, code: code.to_string(), allow, stop })
    }

    pub fn set_allow(&self, a: Allow) {
        if let Ok(mut x) = self.allow.lock() { *x = a; }
    }
}

impl Drop for Server {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

/// Six random digits.
fn code() -> String {
    let mut raw = [0u8; 6];
    let _ = getrandom::fill(&mut raw);
    raw.iter().map(|b| char::from(b'0' + b % 10)).collect()
}

struct Request { method: String, path: String, cookie: String, body: String }

fn read_request(s: &mut TcpStream) -> Option<Request> {
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    let mut r = BufReader::new(s.try_clone().ok()?);
    let mut first = String::new();
    r.read_line(&mut first).ok()?;
    let mut parts = first.split_whitespace();
    let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
    let (mut len, mut cookie) = (0usize, String::new());
    for _ in 0..64 {
        let mut h = String::new();
        if r.read_line(&mut h).ok()? == 0 || h.trim().is_empty() { break; }
        let (k, v) = h.split_once(':')?;
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().ok()?,
            "cookie" => cookie = v.trim().to_string(),
            _ => {}
        }
    }
    let mut body = vec![0u8; len.min(1024)];
    r.read_exact(&mut body).ok()?;
    Some(Request { method, path, cookie, body: String::from_utf8_lossy(&body).into_owned() })
}

fn reply(s: &mut TcpStream, status: &str, kind: &str, extra: &str, body: &str) -> std::io::Result<()> {
    write!(s, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n{extra}\r\n{body}", body.len())
}

fn serve(mut s: TcpStream, peer: IpAddr, sh: &Shared) -> std::io::Result<()> {
    let allow = sh.allow.lock().map(|a| a.clone()).unwrap_or(Allow::Here);
    if !allowed(peer, &allow) {
        return reply(&mut s, "403 Forbidden", "text/plain", "", "This device isn't the one picked in TACCO's Dashboard screen.");
    }
    let Some(req) = read_request(&mut s) else { return Ok(()) };
    let local = match peer { IpAddr::V6(v) => v.to_ipv4_mapped().map_or(v.is_loopback(), |m| m.is_loopback()), IpAddr::V4(v) => v.is_loopback() };
    let paired = local || req.cookie.split(';').any(|c| c.trim() == format!("tacco_dash={}", sh.token));
    let (status, kind, extra, body) = route(&req, paired, sh);
    reply(&mut s, status, kind, &extra, &body)
}

fn route(req: &Request, paired: bool, sh: &Shared) -> (&'static str, &'static str, String, String) {
    const JSON: &str = "application/json";
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => ("200 OK", "text/html; charset=utf-8", String::new(), PAGE.to_string()),
        ("GET", "/state") if paired => ("200 OK", JSON, String::new(), sh.board.json()),
        ("GET", "/state") => ("401 Unauthorized", JSON, String::new(), r#"{"pair":true}"#.into()),
        ("POST", "/pair") => {
            let mut m = sh.misses.lock().unwrap_or_else(|e| e.into_inner());
            if m.1.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                return ("429 Too Many Requests", JSON, String::new(), r#"{"error":"Too many wrong codes. Wait a minute."}"#.into());
            }
            let typed: String = req.body.chars().filter(char::is_ascii_digit).collect();
            if typed == sh.code {
                *m = (0, None);
                let cookie = format!("Set-Cookie: tacco_dash={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000\r\n", sh.token);
                ("200 OK", JSON, cookie, r#"{"ok":true}"#.into())
            } else {
                m.0 += 1;
                if m.0 >= TRIES { *m = (0, Some(Instant::now())); }
                ("403 Forbidden", JSON, String::new(), r#"{"error":"That isn't the code TACCO shows."}"#.into())
            }
        }
        ("POST", p) if p.starts_with("/act/") => {
            if !paired { return ("401 Unauthorized", JSON, String::new(), r#"{"pair":true}"#.into()); }
            let id = &p[5..];
            let Some((_, id, label)) = ACTIONS.iter().find(|(_, a, _)| *a == id) else {
                return ("404 Not Found", JSON, String::new(), r#"{"error":"Not an action TACCO sends."}"#.into());
            };
            let r = sh.game.lock().map_err(|_| "busy".to_string()).and_then(|mut g| g.trigger(id));
            match r {
                Ok(()) => ("200 OK", JSON, String::new(), serde_json::json!({ "ok": true, "said": label }).to_string()),
                Err(e) => ("200 OK", JSON, String::new(), serde_json::json!({ "ok": false, "error": e }).to_string()),
            }
        }
        _ => ("404 Not Found", "text/plain", String::new(), "Not here.".into()),
    }
}

/// A device on your Tailscale network.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub ip: IpAddr,
    pub online: bool,
    pub os: String,
}

/// This computer's Tailscale name (for the address to open) and the other devices, from `tailscale status --json`.
pub fn tailscale_devices(json: &str) -> (Option<String>, Vec<Device>) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return (None, Vec::new()) };
    let name = |p: &serde_json::Value| {
        let dns = p["DNSName"].as_str().unwrap_or("").trim_end_matches('.');
        if dns.is_empty() { p["HostName"].as_str().unwrap_or("").to_string() } else { dns.to_string() }
    };
    let me = v.get("Self").map(name).filter(|n| !n.is_empty());
    let mut out: Vec<Device> = v["Peer"].as_object().into_iter().flat_map(|m| m.values()).filter_map(|p| {
        let ip = p["TailscaleIPs"].as_array()?.iter().filter_map(|i| i.as_str()?.parse::<IpAddr>().ok()).find(IpAddr::is_ipv4)?;
        let host = p["HostName"].as_str().filter(|h| !h.is_empty()).map(str::to_string).unwrap_or_else(|| name(p));
        Some(Device { name: host, ip, online: p["Online"].as_bool().unwrap_or(false), os: p["OS"].as_str().unwrap_or("").to_string() })
    }).collect();
    out.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    (me, out)
}

/// Runs this computer's Tailscale to list devices. Nothing is sent anywhere by us; Tailscale answers from its own state.
pub fn read_tailscale() -> Result<String, String> {
    let exes: &[&str] = if cfg!(windows) { &["tailscale", r"C:\Program Files\Tailscale\tailscale.exe"] } else { &["tailscale", "/Applications/Tailscale.app/Contents/MacOS/Tailscale"] };
    for exe in exes {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(["status", "--json"]);
        #[cfg(windows)]
        { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
        if let Ok(o) = cmd.output() {
            if o.status.success() { return Ok(String::from_utf8_lossy(&o.stdout).into_owned()); }
        }
    }
    Err("Tailscale isn't running on this computer, so no devices are listed. Start it and sign in, or pick Home network.".into())
}

/// The monitor that isn't the main one: (left, top, width, height) in screen pixels. None with one monitor or off
/// Windows.
pub fn second_monitor() -> Option<(i32, i32, i32, i32)> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{LPARAM, RECT};
        use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
        use windows::core::BOOL;
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
            let found = unsafe { &mut *(data.0 as *mut Vec<(bool, RECT)>) };
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() { found.push((info.dwFlags & 1 != 0, info.rcMonitor)); }
            BOOL(1)
        }
        let mut found: Vec<(bool, RECT)> = Vec::new();
        unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut found as *mut _ as isize)); }
        return found.into_iter().find(|(primary, _)| !primary).map(|(_, r)| (r.left, r.top, r.right - r.left, r.bottom - r.top));
    }
    #[allow(unreachable_code)]
    None
}

/// Opens `url` as an app window (no tabs or address bar) filling `rect`, with Edge, which every Windows PC has. Edge
/// keeps this window's own profile in `profile`, so it doesn't touch your usual browser.
pub fn open_on(url: &str, rect: (i32, i32, i32, i32), profile: &std::path::Path) -> Result<(), String> {
    let args = [
        format!("--app={url}"),
        format!("--window-position={},{}", rect.0, rect.1),
        format!("--window-size={},{}", rect.2, rect.3),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".to_string(),
    ];
    let edges = [r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"];
    let exe = edges.iter().find(|e| std::path::Path::new(e).exists()).ok_or("Microsoft Edge wasn't found, so the dashboard can't open on the second monitor. Open the address below in any browser instead.")?;
    std::process::Command::new(exe).args(args).spawn().map(|_| ()).map_err(|e| format!("Edge didn't start ({e})."))
}

/// The dashboard page: plain, dark, readable at a glance, no pictures. Polls /state four times a second.
const PAGE: &str = r##"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>TACCO</title>
<style>
:root{--bg:#0f1115;--panel:#171a21;--line:#262b36;--text:#e6e8ec;--muted:#8b93a3;--ok:#3fb950;--warn:#d29922;--bad:#f85149;--busy:#58a6ff}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:16px/1.4 system-ui,Segoe UI,sans-serif}
header{display:flex;align-items:center;gap:12px;padding:10px 16px;border-bottom:1px solid var(--line)}
h1{font-size:18px;margin:0;letter-spacing:.06em}.dot{width:10px;height:10px;border-radius:50%;background:var(--muted);display:inline-block}
.st{display:flex;align-items:center;gap:8px;color:var(--muted);font-size:14px}
main{display:grid;grid-template-columns:repeat(auto-fit,minmax(260px,1fr));gap:12px;padding:12px}
section{background:var(--panel);border:1px solid var(--line);border-radius:8px;padding:12px}
h2{font-size:13px;color:var(--muted);margin:0 0 8px;text-transform:uppercase;letter-spacing:.08em}
.row{display:flex;justify-content:space-between;padding:3px 0}.v{font-variant-numeric:tabular-nums;font-weight:600}
.bar{height:6px;background:var(--line);border-radius:3px;margin:2px 0 6px}.bar i{display:block;height:100%;border-radius:3px;background:var(--ok)}
.btns{display:grid;grid-template-columns:repeat(auto-fill,minmax(120px,1fr));gap:8px}
button{background:#222836;color:var(--text);border:1px solid var(--line);border-radius:6px;padding:14px 8px;font:inherit;font-size:14px;touch-action:manipulation}
button:active{background:#2d3546}.said{color:var(--muted);font-size:14px;padding:2px 0}
#pair{max-width:360px;margin:15vh auto;text-align:center}#pair input{font-size:28px;letter-spacing:.3em;width:220px;text-align:center;padding:8px;background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:6px}
.hide{display:none}
</style></head><body>
<header><h1>TACCO</h1><span class="st"><span class="dot" id="dot"></span><span id="link">Starting</span></span><span class="st" id="note"></span></header>
<div id="pair" class="hide"><p>Type the pairing code TACCO shows under Dashboard screen.</p>
<input id="code" inputmode="numeric" maxlength="6" autocomplete="off"><p><button id="go">Pair</button></p><p class="said" id="perr"></p></div>
<main id="dash" class="hide">
<section id="ship"><h2>Ship</h2><div id="shipv"></div></section>
<section id="flight"><h2>Flight</h2><div id="flightv"></div></section>
<section id="you"><h2>You</h2><div id="youv"></div></section>
<section><h2>Callouts</h2><div id="said"></div></section>
<section style="grid-column:1/-1"><h2>Actions</h2><div class="btns" id="btns"></div></section>
</main>
<script>
const $=id=>document.getElementById(id);let seq=-1,built=false;
const colors={ok:'var(--ok)',busy:'var(--busy)',warn:'var(--warn)',bad:'var(--bad)'};
function esc(t){return String(t).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))}
function num(v,u,d=0){return v==null?'\u2014':Number(v).toLocaleString(undefined,{maximumFractionDigits:d})+(u?' '+u:'')}
function onoff(v,a,b){return v==null?'\u2014':(v?a:b)}
function row(k,v){return '<div class="row"><span>'+esc(k)+'</span><span class="v">'+esc(v)+'</span></div>'}
function bar(k,v){const p=v==null?0:Math.max(0,Math.min(100,v));const c=p<25?'var(--bad)':p<50?'var(--warn)':'var(--ok)';
 return row(k,num(v,'%'))+'<div class="bar"><i style="width:'+p+'%;background:'+c+'"></i></div>'}
function draw(d){const s=d.state||{};$('dot').style.background=colors[d.status]||'var(--muted)';$('link').textContent=d.link||'Not reading the game';
 const seated=s.ship!=null;$('ship').classList.toggle('hide',!seated);$('flight').classList.toggle('hide',!seated);
 $('shipv').innerHTML=row('Ship',s.ship||'\u2014')+bar('Hull',s.hull)+bar('Shields',s.shield)+row('Power',onoff(s.power,'On','Off'))
  +row('Warnings',(s.warnings&&s.warnings.length)?s.warnings.join(', '):'None')+row('Decoys',num(s.decoys))+row('Noise',num(s.noise));
 $('flightv').innerHTML=row('Speed',num(s.speed,'m/s'))+row('Altitude',num(s.altitude,'m'))+row('Above ground',num(s.radar_altitude,'m'))
  +row('Climb',num(s.vertical_speed,'m/s',1))+row('Heading',num(s.heading,'\u00b0'))+row('Landing gear',onoff(s.gear_down,'Down','Up'))+bar('Hydrogen',s.hydrogen)+bar('Quantum fuel',s.quantum);
 $('youv').innerHTML=bar('Health',s.health)+bar('Oxygen',s.oxygen)+row('Temperature',num(s.temperature,'\u00b0C'))
  +row('Armistice zone',onoff(s.armistice,'Inside','Outside'))+row('Comms',onoff(s.comms,'In range','Out of range'));
 $('said').innerHTML=(d.said||[]).map(t=>'<div class="said">'+esc(t)+'</div>').join('')||'<div class="said">None yet</div>';
 if(!built){built=true;$('btns').innerHTML=(d.actions||[]).map(a=>'<button data-id="'+esc(a.id)+'">'+esc(a.label)+'</button>').join('');}}
async function tick(){try{const r=await fetch('/state',{cache:'no-store'});if(r.status==401){$('pair').classList.remove('hide');$('dash').classList.add('hide');return;}
 const d=await r.json();$('pair').classList.add('hide');$('dash').classList.remove('hide');if(d.seq!==seq){seq=d.seq;draw(d);}}
 catch(e){$('dot').style.background='var(--bad)';$('link').textContent='Lost contact with TACCO';}}
$('btns').addEventListener('click',async e=>{const b=e.target.closest('button');if(!b)return;
 const r=await fetch('/act/'+encodeURIComponent(b.dataset.id),{method:'POST'});const d=await r.json().catch(()=>({}));
 $('note').textContent=d.ok?d.said:(d.error||'Not sent');setTimeout(()=>$('note').textContent='',3000);});
$('go').addEventListener('click',async()=>{const r=await fetch('/pair',{method:'POST',body:$('code').value});const d=await r.json().catch(()=>({}));
 if(d.ok){seq=-1;tick();}else{$('perr').textContent=d.error||'Not paired';}});
setInterval(tick,250);tick();
</script></body></html>"##;

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeGame(Arc<Mutex<Vec<String>>>);
    impl Game for FakeGame {
        fn trigger(&mut self, a: &str) -> Result<(), String> { self.0.lock().unwrap().push(a.into()); Ok(()) }
    }

    fn ask(port: u16, text: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(text.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn only_this_computer_the_picked_device_or_home_addresses_get_in() {
        let ts: IpAddr = "100.101.102.103".parse().unwrap();
        assert!(allowed("127.0.0.1".parse().unwrap(), &Allow::Here));
        assert!(allowed("::ffff:127.0.0.1".parse().unwrap(), &Allow::Here));
        assert!(!allowed(ts, &Allow::Here));
        assert!(allowed(ts, &Allow::Device(ts)));
        assert!(!allowed("100.64.0.9".parse().unwrap(), &Allow::Device(ts)), "another Tailscale device");
        assert!(allowed("192.168.1.40".parse().unwrap(), &Allow::HomeNetwork));
        assert!(allowed(ts, &Allow::HomeNetwork));
        assert!(!allowed("8.8.8.8".parse().unwrap(), &Allow::HomeNetwork), "never the internet");
        assert!(!allowed("100.128.0.1".parse().unwrap(), &Allow::HomeNetwork), "outside Tailscale's range");
    }

    #[test]
    fn the_board_shows_readings_callouts_and_the_actions() {
        let b = Board::new();
        let s = Telemetry { ship: Some("Cutlass Black".into()), hull: Some(80.0), gear_down: Some(true), ..Default::default() };
        let c = Callout { t: 0, rule: "gear".into(), key: "gear".into(), text: "Gear still down".into(), priority: 5 };
        b.update(5, &s, &[c]);
        b.link("ok", "Reading the game");
        let v: serde_json::Value = serde_json::from_str(&b.json()).unwrap();
        assert_eq!(v["state"]["ship"], "Cutlass Black");
        assert_eq!(v["state"]["gear_down"], true);
        assert_eq!(v["said"][0], "Gear still down");
        assert_eq!(v["status"], "ok");
        assert_eq!(v["actions"].as_array().unwrap().len(), ACTIONS.len());
        assert_eq!(v["seq"], 2);
    }

    #[test]
    fn the_server_serves_the_page_state_and_sends_only_allowed_actions() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let board = Board::new();
        board.link("ok", "Reading the game");
        let srv = Server::start_on(board, FakeGame(sent.clone()), Allow::Here, 47_841, "TOKEN", "123456").unwrap();
        let p = srv.port;
        assert!(ask(p, "GET / HTTP/1.1\r\n\r\n").contains("<title>TACCO</title>"));
        assert!(ask(p, "GET /state HTTP/1.1\r\n\r\n").contains("Reading the game"), "this computer needs no pairing");
        assert!(ask(p, "POST /act/v_deploy_landing_system HTTP/1.1\r\nContent-Length: 0\r\n\r\n").contains("Gear down"));
        assert!(ask(p, "POST /act/v_self_destruct HTTP/1.1\r\nContent-Length: 0\r\n\r\n").starts_with("HTTP/1.1 404"));
        assert_eq!(*sent.lock().unwrap(), ["v_deploy_landing_system"]);
        let wrong = ask(p, "POST /pair HTTP/1.1\r\nContent-Length: 6\r\n\r\n000000");
        assert!(wrong.starts_with("HTTP/1.1 403"));
        let right = ask(p, "POST /pair HTTP/1.1\r\nContent-Length: 6\r\n\r\n123456");
        assert!(right.contains("Set-Cookie: tacco_dash=TOKEN;") && right.contains("HttpOnly"));
    }

    #[test]
    fn five_wrong_codes_pause_pairing() {
        let srv = Server::start_on(Board::new(), FakeGame(Default::default()), Allow::Here, 47_861, "T", "123456").unwrap();
        for _ in 0..TRIES { ask(srv.port, "POST /pair HTTP/1.1\r\nContent-Length: 1\r\n\r\n9"); }
        assert!(ask(srv.port, "POST /pair HTTP/1.1\r\nContent-Length: 6\r\n\r\n123456").starts_with("HTTP/1.1 429"));
    }

    #[test]
    fn tailscale_devices_come_from_its_status() {
        let json = r#"{"Self":{"DNSName":"gaming-pc.tail1234.ts.net.","HostName":"gaming-pc","TailscaleIPs":["100.70.1.1"]},
          "Peer":{"a":{"HostName":"legion-go","DNSName":"legion-go.tail1234.ts.net.","TailscaleIPs":["100.70.1.2","fd7a:115c:a1e0::2"],"Online":true,"OS":"windows"},
                  "b":{"HostName":"old-phone","TailscaleIPs":["100.70.1.3"],"Online":false,"OS":"android"},
                  "c":{"HostName":"broken","TailscaleIPs":[]}}}"#;
        let (me, d) = tailscale_devices(json);
        assert_eq!(me.as_deref(), Some("gaming-pc.tail1234.ts.net"));
        assert_eq!(d.len(), 2);
        assert_eq!(d[0], Device { name: "legion-go".into(), ip: "100.70.1.2".parse().unwrap(), online: true, os: "windows".into() });
        assert!(!d[1].online, "online devices first");
        assert_eq!(tailscale_devices("not json"), (None, Vec::new()));
    }
}
