// Settings, Mesh, Wi-Fi band (Bob's wifi-tune.js). A model split across graphics cards sends every word over the home
// network and back, so the Wi-Fi band this computer sits on matters: Windows picks it by itself, and often picks a slow
// or weak one.
// Check (no administrator rights): the band in use, how strong it is, and what the router offers under the same name.
// Calibrate (a click, and one Windows prompt): tries each band that is offered and strong enough, times the trip to
// another Mesh device on each (or to the router when none is near) and keeps the quickest. Put it back undoes that.
// The administrator part stays small: an elevated PowerShell, handed over inline so no other program can swap a script
// file, that knows one card, one setting and the values that setting already offers. It takes a number from a file in
// the data folder and sets that value, nothing else; a minute without one and it restores the first value. All
// measuring and choosing happens here. Windows only: elsewhere the answer says what to do instead.

use crate::agent::jsre;
use crate::phone::encode;
use crate::runner::Ran;
use crate::{js, mesh, Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A band weaker than this (dBm) is used only when nothing stronger works.
pub const FLOOR: i64 = -70;
const BANDS: [&str; 3] = ["2.4", "5", "6"];

/// The connected Wi-Fi: its band, channel, signal in dBm and link rate in Mbit/s.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub ssid: String,
    pub band: String,
    pub channel: u32,
    pub rssi: Option<i64>,
    pub rate: u32,
}

/// One band the router offers under this network's name.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub band: String,
    pub dbm: i64,
}

/// The card's own band setting: `choices` maps a band to the value that means it; `values` starts with the one set now.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub name: String,
    pub now: String,
    pub choices: Vec<(String, String)>,
    pub values: Vec<String>,
}

impl Setting {
    fn value(&self, band: &str) -> Option<&String> {
        self.choices.iter().find(|c| c.0 == band).map(|c| &c.1)
    }
}

/// What can be seen of this computer's Wi-Fi without administrator rights.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub wifi: Wifi,
    pub offers: Vec<Offer>,
    pub adapter: String,
    pub gateway: String,
    pub setting: Option<Setting>,
}

/// Windows' signal percent as dBm (its own rule).
fn dbm(pct: i64) -> i64 {
    (pct as f64 / 2.0 - 100.0).round() as i64
}

fn band_in(s: &str) -> String {
    jsre::first(r"(2\.4|5|6)\s*GHz", "i", s).and_then(|c| c[1].clone()).map(|m| m.1).unwrap_or_default()
}

fn band_of_channel(ch: u32) -> &'static str {
    match ch {
        1..=14 => "2.4",
        32..=177 => "5",
        _ => "",
    }
}

fn percent(v: &str) -> Option<i64> {
    v.strip_suffix('%').and_then(|n| n.trim().parse().ok()).filter(|n| (0..=100).contains(n))
}

fn is_channel(key: &str) -> bool {
    ["channel", "kanal", "canal", "canale"].contains(&key.to_lowercase().as_str())
}

/// "label : value", the label up to the first colon.
fn pair(line: &str) -> Option<(&str, &str)> {
    line.split_once(':').map(|(k, v)| (k.trim(), v.trim())).filter(|(k, _)| !k.is_empty())
}

/// "netsh wlan show interfaces": the connected Wi-Fi, or None. Labels are in Windows' own language, so values are read
/// by their shape where that is possible (a band says GHz, a signal ends in %, an RSSI is below zero).
pub fn interfaces(text: &str) -> Option<Wifi> {
    let mut w = Wifi::default();
    let mut signal = None;
    for (key, val) in text.lines().filter_map(pair) {
        if key.eq_ignore_ascii_case("SSID") && w.ssid.is_empty() {
            w.ssid = val.into();
        } else if w.band.is_empty() && !key.to_uppercase().contains("SSID") && !band_in(val).is_empty() {
            w.band = band_in(val);
        } else if w.rssi.is_none() && val.starts_with('-') && val.parse::<i64>().is_ok_and(|n| n > -1000) {
            w.rssi = val.parse().ok();
        } else if signal.is_none() && percent(val).is_some() {
            signal = percent(val);
        } else if key.to_lowercase().contains("(mbps)") {
            w.rate = w.rate.max(val.parse::<f64>().map_or(0, |n| n.round() as u32));
        } else if is_channel(key) {
            w.channel = val.parse().unwrap_or(w.channel);
        }
    }
    if w.ssid.is_empty() {
        return None;
    }
    if w.band.is_empty() {
        w.band = band_of_channel(w.channel).into();
    }
    w.rssi = w.rssi.or(signal.map(dbm));
    Some(w)
}

/// "netsh wlan show networks mode=bssid": the bands offered under this network's name, strongest first, one per band.
pub fn networks(text: &str, ssid: &str) -> Vec<Offer> {
    let mut best: Vec<(String, i64)> = vec![];
    let mut mine = false;
    let mut ap: Option<(String, u32, Option<i64>)> = None;
    let mut done = |ap: &mut Option<(String, u32, Option<i64>)>| {
        let Some((band, ch, Some(sig))) = ap.take() else { return };
        let band = if band.is_empty() { band_of_channel(ch).to_string() } else { band };
        if band.is_empty() {
            return;
        }
        match best.iter_mut().find(|b| b.0 == band) {
            Some(b) => b.1 = b.1.max(sig),
            None => best.push((band, sig)),
        }
    };
    for (key, val) in text.lines().filter_map(pair) {
        let words: Vec<&str> = key.split_whitespace().collect();
        let numbered = words.len() == 2 && words[1].parse::<u32>().is_ok();
        if numbered && words[0].eq_ignore_ascii_case("SSID") {
            done(&mut ap);
            mine = val == ssid;
        } else if !mine {
            continue;
        } else if numbered && words[0].eq_ignore_ascii_case("BSSID") {
            done(&mut ap);
            ap = Some((String::new(), 0, None));
        } else if let Some(a) = ap.as_mut() {
            if a.0.is_empty() && !band_in(val).is_empty() {
                a.0 = band_in(val);
            } else if a.2.is_none() && percent(val).is_some() {
                a.2 = percent(val);
            } else if is_channel(key) {
                a.1 = val.parse().unwrap_or(a.1);
            }
        }
    }
    done(&mut ap);
    best.sort_by_key(|b| -b.1);
    best.into_iter().map(|(band, sig)| Offer { band, dbm: dbm(sig) }).collect()
}

/// Which band one of the setting's values means: 2.4, 5, 6, any (no preference), or nothing.
pub fn band_of_value(v: &str) -> &'static str {
    let is = |p: &str| jsre::test(p, "i", v);
    if is(r"2\.4\s*G|(^|[^\d.])2G\b") {
        "2.4"
    } else if is(r"(^|[^\d.])6(\.\d)?\s*G") {
        "6"
    } else if is(r"(^|[^\d.])5(\.\d)?\s*G") {
        "5"
    } else if is(r"no pref|auto|default|dual|both|\ball\b|\bany\b|none") {
        "any"
    } else {
        ""
    }
}

/// The card's band setting among its advanced properties ("Preferred Band" on most cards), or None when it has none.
pub fn band_setting(props: &Value) -> Option<Setting> {
    // PowerShell writes a list of one as the thing itself.
    let list = |v: &Value| match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        one => vec![one.clone()],
    };
    list(props).iter().find_map(|p| {
        let name = js::string_or_empty(p.get("DisplayName"));
        let low = name.to_lowercase();
        if !low.contains("band") || ["width", "channel", "mode"].iter().any(|w| low.contains(w)) {
            return None;
        }
        let valid: Vec<String> = list(&p["ValidDisplayValues"]).iter().map(|v| js::string(Some(v))).collect();
        let mut choices: Vec<(String, String)> = vec![];
        for v in &valid {
            let b = band_of_value(v);
            if !b.is_empty() && !choices.iter().any(|c| c.0 == b) {
                choices.push((b.into(), v.clone()));
            }
        }
        if choices.iter().filter(|c| BANDS.contains(&c.0.as_str())).count() < 2 {
            return None;
        }
        let now = js::string_or_empty(p.get("DisplayValue"));
        let values = std::iter::once(now.clone()).chain(valid.into_iter().filter(|v| *v != now)).collect();
        Some(Setting { name, now, choices, values })
    })
}

/// Read without administrator rights: the Wi-Fi card that is up, its advanced properties and the router's address.
const READ: &str = "$a = Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Up' -and ($_.NdisPhysicalMedium -eq 9 -or $_.PhysicalMediaType -match '802\\.11') } | Select-Object -First 1; \
if (-not $a) { '{}'; exit 0 }; \
$p = @(Get-NetAdapterAdvancedProperty -Name $a.Name -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName } | ForEach-Object { @{ DisplayName = [string]$_.DisplayName; DisplayValue = [string]$_.DisplayValue; ValidDisplayValues = @($_.ValidDisplayValues | ForEach-Object { [string]$_ }) } }); \
$g = (Get-NetRoute -DestinationPrefix '0.0.0.0/0' -InterfaceIndex $a.ifIndex -ErrorAction SilentlyContinue | Sort-Object RouteMetric | Select-Object -First 1).NextHop; \
@{ name = [string]$a.Name; gateway = [string]$g; props = $p } | ConvertTo-Json -Depth 5 -Compress";

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The administrator part. values[0] is what the setting said before. A step file holds "<turn> <index>"; each turn is
/// answered with a file ack<turn> ("1", or "0 why"). "done" ends it; a minute with no step puts values[0] back.
pub fn worker_script(adapter: &str, set: &Setting, dir: &Path) -> String {
    let values: Vec<String> = set.values.iter().map(|v| quoted(v)).collect();
    [
        format!("$d = {}; $n = {}; $s = {}; $v = @({})", quoted(&dir.to_string_lossy()), quoted(adapter), quoted(&set.name), values.join(", ")).as_str(),
        "Set-Content -LiteralPath (Join-Path $d 'ready') -Value '1'",
        "$idle = 0; $last = 0; $f = Join-Path $d 'step'",
        "while ($idle -lt 240) {",
        "  if (Test-Path -LiteralPath $f) {",
        "    $t = ([string](Get-Content -LiteralPath $f -Raw)).Trim(); Remove-Item -LiteralPath $f -Force; $idle = 0",
        "    if ($t -eq 'done') { break }",
        "    $q = $t -split ' '; $turn = 0; $i = -1",
        "    if ($q.Count -eq 2 -and [int]::TryParse($q[0], [ref]$turn) -and [int]::TryParse($q[1], [ref]$i) -and $i -ge 0 -and $i -lt $v.Count) {",
        "      $ok = '1'; try { Set-NetAdapterAdvancedProperty -Name $n -DisplayName $s -DisplayValue $v[$i] -ErrorAction Stop; $last = $i } catch { $ok = '0 ' + $_.Exception.Message }",
        "      Set-Content -LiteralPath (Join-Path $d ('ack' + $turn)) -Value $ok",
        "    }",
        "  } else { Start-Sleep -Milliseconds 250; $idle++ }",
        "}",
        "if ($idle -ge 240 -and $last -ne 0) { Set-NetAdapterAdvancedProperty -Name $n -DisplayName $s -DisplayValue $v[0] -ErrorAction SilentlyContinue }",
    ]
    .join("\n")
}

fn elevate(script: &str) -> String {
    format!("$p = Start-Process -FilePath powershell.exe -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{}'; exit $p.ExitCode", encode(script))
}

/// What this needs of the computer.
pub trait Host: Sync {
    /// Node's platform name.
    fn platform(&self) -> &str;
    fn run(&self, exe: &str, args: &[&str], timeout: Duration) -> Result<Ran, String>;
    /// One trip there and back in milliseconds, or None when nothing answered.
    fn trip(&self, at: &str) -> Option<f64>;
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

const LOOK: Duration = Duration::from_secs(180);
const PLAIN: [&str; 3] = ["-NoProfile", "-NonInteractive", "-Command"];

/// A program's output and whether it ended well.
fn out(r: &Result<Ran, String>) -> (bool, String) {
    r.as_ref().map_or((false, String::new()), |x| (x.code == Some(0), String::from_utf8_lossy(&x.stdout).into_owned()))
}

fn powershell(h: &dyn Host, script: &str, timeout: Duration) -> Result<Ran, String> {
    h.run("powershell.exe", &[PLAIN[0], PLAIN[1], PLAIN[2], script], timeout)
}

/// Whether an elevated run failed because Windows' prompt was declined.
fn declined(r: &Result<Ran, String>) -> bool {
    match r {
        Ok(x) => String::from_utf8_lossy(&x.stderr).to_lowercase().contains("cancel"),
        Err(e) => e.to_lowercase().contains("cancel"),
    }
}

/// What can be seen of this computer's Wi-Fi, or why nothing can.
pub fn view(h: &dyn Host) -> Result<View, String> {
    match h.platform() {
        "win32" => {}
        "linux" => return Err("Wi-Fi calibration works on Windows only. On Linux you can pin the band yourself: nmcli connection modify \"<your network>\" 802-11-wireless.band a (that is 5 GHz; bg is 2.4 GHz), then nmcli connection up \"<your network>\".".into()),
        _ => return Err("Wi-Fi calibration works on Windows only. A Mac picks the band itself; if it picks badly, give the 5 GHz band its own name on the router and join that one.".into()),
    }
    let (a, b, c) = std::thread::scope(|s| {
        let a = s.spawn(|| out(&h.run("netsh", &["wlan", "show", "interfaces"], LOOK)));
        let b = s.spawn(|| out(&h.run("netsh", &["wlan", "show", "networks", "mode=bssid"], LOOK)));
        let c = out(&powershell(h, READ, LOOK));
        (a.join().unwrap_or_default(), b.join().unwrap_or_default(), c)
    });
    let Some(wifi) = interfaces(&a.1) else {
        return Err(if a.0 { "This computer isn't on Wi-Fi right now, so there is nothing to calibrate. A cable is faster anyway." } else { "Windows didn't give the Wi-Fi details. Newer Windows versions need Location switched on for that (Settings, Privacy & security, Location)." }.into());
    };
    let j: Value = serde_json::from_str(c.1.trim()).unwrap_or(Value::Null);
    let text = |k: &str| js::string_or_empty(j.get(k));
    Ok(View { offers: networks(&b.1, &wifi.ssid), setting: band_setting(&j["props"]), adapter: text("name"), gateway: text("gateway"), wifi })
}

fn radio(w: &Wifi) -> String {
    let mut s = format!("{} GHz", if w.band.is_empty() { "?" } else { &w.band });
    if w.channel > 0 {
        s += &format!(", channel {}", w.channel);
    }
    s + &strength(w.rssi, w.rate)
}

fn strength(rssi: Option<i64>, rate: u32) -> String {
    let mut s = rssi.map(|r| format!(", signal {r} dBm")).unwrap_or_default();
    if rate > 0 {
        s += &format!(", {rate} Mbit/s");
    }
    s
}

fn weak(rssi: Option<i64>) -> bool {
    rssi.is_some_and(|r| r < FLOOR)
}

/// The Check button's answer. The network's name stays out of it.
pub fn says(v: &View) -> String {
    let mut lines = vec![format!("This computer's Wi-Fi is on {}{}.", radio(&v.wifi), if weak(v.wifi.rssi) { " (weak)" } else { "" })];
    let others: Vec<&Offer> = v.offers.iter().filter(|o| o.band != v.wifi.band).collect();
    lines.push(if others.is_empty() {
        "Your router offers no other band under this name.".into()
    } else {
        let each: Vec<String> = others.iter().map(|o| format!("{} GHz (about {} dBm here{})", o.band, o.dbm, if o.dbm < FLOOR { ", weak" } else { "" })).collect();
        format!("Your router also offers {} under the same name.", each.join(" and "))
    });
    lines.push(match &v.setting {
        None => "This Wi-Fi card has no band setting to change, so Calibrate can only time it. To move it, give the band you want its own name on the router and join that.".into(),
        Some(s) => format!("The card's setting \"{}\" says \"{}\".{}", s.name, s.now, if others.iter().any(|o| o.dbm >= FLOOR) { " Calibrate can try the other band and keep the faster one." } else { "" }),
    });
    lines.join(" ")
}

/// One band as it was timed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timed {
    pub band: String,
    pub ok: bool,
    pub why: String,
    pub rssi: Option<i64>,
    pub rate: u32,
    pub n: usize,
    pub lost: usize,
    pub median: Option<f64>,
    pub worst: f64,
}

const TRIPS: usize = 30;

fn time_link(h: &dyn Host, at: &str, band: &str, rssi: Option<i64>, rate: u32) -> Timed {
    let mut got: Vec<f64> = vec![];
    for i in 0..TRIPS {
        got.extend(h.trip(at));
        if i + 1 < TRIPS {
            h.sleep(Duration::from_millis(100));
        }
    }
    got.sort_by(f64::total_cmp);
    Timed { band: band.into(), ok: true, why: String::new(), rssi, rate, n: TRIPS, lost: TRIPS - got.len(), median: got.get(got.len() / 2).copied(), worst: got.last().copied().unwrap_or(0.0) }
}

/// The best band of those tried: the quickest trip (the middle one plus a quarter of the worst, since one late word in
/// ten is felt) among those that lost at most a fifth and are strong enough. If none is that strong, the strongest.
/// When two are as quick as each other, the one with the faster link. None when none worked.
pub fn pick(results: &[Timed]) -> Option<&Timed> {
    let live: Vec<&Timed> = results.iter().filter(|r| r.ok && r.median.is_some() && r.lost * 5 <= r.n).collect();
    let strong: Vec<&Timed> = live.iter().copied().filter(|r| !weak(r.rssi)).collect();
    // The first of equals, as Bob's reduce keeps it.
    let pool = if strong.is_empty() { live.iter().rev().max_by_key(|r| r.rssi.unwrap_or(-999)).map(|r| vec![*r])? } else { strong };
    let score = |r: &Timed| r.median.unwrap_or(f64::INFINITY) + r.worst / 4.0;
    let best = pool.iter().map(|r| score(r)).fold(f64::INFINITY, f64::min);
    pool.into_iter().filter(|r| score(r) <= best * 1.1 + 1.0).rev().max_by_key(|r| (r.rate, score(r) <= best))
}

fn ms(x: f64) -> String {
    if x < 10.0 { format!("{x:.1}") } else { format!("{x:.0}") }
}

fn line(r: &Timed) -> String {
    match r.median.filter(|_| r.ok) {
        Some(m) => {
            let lost = if r.lost > 0 { format!(", {} of {} unanswered", r.lost, r.n) } else { String::new() };
            format!("{} GHz: {} ms there and back (worst {}{lost}){}", r.band, ms(m), ms(r.worst), strength(r.rssi, r.rate))
        }
        None => format!("{} GHz: {}", r.band, if r.why.is_empty() { "no answer" } else { &r.why }),
    }
}

/// What Calibrate or Put it back came to. `keep`: Some(what Put it back needs, or null) when that changed.
#[derive(Debug, Default)]
pub struct Outcome {
    pub ok: bool,
    pub changed: bool,
    pub text: String,
    pub keep: Option<Value>,
    pub log: String,
}

fn stop(text: impl Into<String>) -> Outcome {
    Outcome { text: text.into(), ..Outcome::default() }
}

/// The step files between this program and the elevated one, removed when done.
struct Steps<'a> {
    h: &'a dyn Host,
    dir: PathBuf,
    turn: u32,
}

impl Drop for Steps<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Steps<'_> {
    fn has(&self, f: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(f)).ok().map(|t| t.trim_start_matches('\u{feff}').trim().to_string())
    }

    fn until<T>(&self, wait: Duration, step: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
        for _ in 0..=(wait.as_millis() / step.as_millis()) {
            if let Some(v) = f() {
                return Some(v);
            }
            self.h.sleep(step);
        }
        None
    }

    /// Written beside and renamed, so the elevated side never reads half a step.
    fn say(&self, what: &str) -> std::io::Result<()> {
        let part = self.dir.join("step.part");
        std::fs::write(&part, what)?;
        std::fs::rename(part, self.dir.join("step"))
    }

    fn set(&mut self, set: &Setting, value: &str) -> Result<(), String> {
        let i = set.values.iter().position(|v| v == value).ok_or("that value isn't offered")?;
        self.turn += 1;
        self.say(&format!("{} {i}", self.turn)).map_err(|e| e.to_string())?;
        let ack = format!("ack{}", self.turn);
        // An empty file is one still being written.
        match self.until(Duration::from_secs(40), Duration::from_millis(250), || self.has(&ack).filter(|t| !t.is_empty())) {
            Some(a) if a == "1" => Ok(()),
            Some(a) => Err(js::slice(Some(a.trim_start_matches('0').trim()).filter(|t| !t.is_empty()).unwrap_or("Windows refused it"), 160)),
            None => Err("Windows didn't answer".into()),
        }
    }

    fn wifi_up(&self) -> Option<Wifi> {
        self.until(Duration::from_secs(30), Duration::from_secs(1), || interfaces(&out(&self.h.run("netsh", &["wlan", "show", "interfaces"], LOOK)).1).filter(|w| !w.band.is_empty()))
    }
}

/// The Calibrate button. `target`: another Mesh device on the home network (its address and name), or None for the
/// router. `was`: what Put it back would restore from an earlier calibration.
pub fn calibrate(h: &dyn Host, data_dir: &Path, target: Option<(String, String)>, was: &Value) -> Outcome {
    let see = match view(h) {
        Ok(v) => v,
        Err(e) => return stop(e),
    };
    let Some((at, name)) = target.or_else(|| (!see.gateway.is_empty()).then(|| (format!("{}:80", see.gateway), "the router".into()))) else {
        return stop("No other Mesh device and no router was found on this home network, so there is nothing to time.");
    };
    let first = time_link(h, &at, &see.wifi.band, see.wifi.rssi, see.wifi.rate);
    let seen = |b: &str| see.offers.iter().find(|o| o.band == b);
    // Bands worth a try: on the card's list, offered by the router, and not the one just timed.
    let tries: Vec<&str> = match &see.setting {
        Some(s) => BANDS.into_iter().filter(|b| s.value(b).is_some() && *b != first.band && (see.offers.is_empty() || seen(b).is_some())).collect(),
        None => vec![],
    };
    let faint = |b: &str| seen(b).is_some_and(|o| o.dbm < FLOOR);
    // All of them weak, and this one too: try them anyway.
    let any = weak(first.rssi) && tries.iter().all(|b| faint(b));
    let (go, left): (Vec<&str>, Vec<&str>) = tries.iter().partition(|b| any || !faint(b));
    let skipped: String = left.iter().map(|b| format!(" {b} GHz is too weak here to try (about {} dBm).", seen(b).map_or(0, |o| o.dbm))).collect();
    let set = match &see.setting {
        Some(s) if !go.is_empty() => s,
        other => {
            let why = if other.is_none() { "This Wi-Fi card has no band setting to change, so it was only timed." } else if !tries.is_empty() { "No other band is strong enough here to be worth trying." } else { "Your router offers this card no other band under this name." };
            return Outcome { ok: true, text: format!("To {name}: {}. {why}{skipped}", line(&first)), ..Outcome::default() };
        }
    };
    if see.adapter.is_empty() {
        return stop("The Wi-Fi card's name couldn't be read, so nothing was changed.");
    }
    let dir = data_dir.join(format!("wifi-calibrate-{}", crate::vault::random_bytes(8).iter().map(|b| format!("{b:02x}")).collect::<String>()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return stop(format!("The data folder couldn't be written ({e}), so nothing was changed."));
    }
    let mut steps = Steps { h, dir: dir.clone(), turn: 0 };
    let over: std::sync::Mutex<Option<Result<Ran, String>>> = std::sync::Mutex::new(None);
    let script = elevate(&worker_script(&see.adapter, set, &dir));
    std::thread::scope(|s| {
        s.spawn(|| {
            let r = powershell(h, &script, Duration::from_secs(900));
            *over.lock().unwrap() = Some(r);
        });
        let ended = || over.lock().unwrap().is_some();
        // As long as a person may take to answer Windows' prompt.
        steps.until(Duration::from_secs(90), Duration::from_millis(250), || (steps.has("ready").is_some() || ended()).then_some(()));
        if steps.has("ready").is_none() {
            // A prompt answered later finds this waiting and ends at once.
            let _ = steps.say("done");
            let no = over.lock().unwrap().as_ref().is_some_and(declined);
            return stop(if no { "The Windows prompt was declined, so nothing changed." } else { "Windows didn't start the calibration, so nothing changed." });
        }
        let mut results = vec![first];
        for band in go {
            let fail = |why: String| Timed { band: band.into(), why, ..Timed::default() };
            let one = match steps.set(set, set.value(band).map_or("", |v| v)) {
                Err(e) => fail(format!("the card wouldn't take it ({e})")),
                Ok(()) => {
                    h.sleep(Duration::from_secs(3));
                    match steps.wifi_up() {
                        None => fail("the Wi-Fi didn't come back on it".into()),
                        Some(w) if w.band != band => fail(format!("the card stayed on {} GHz", w.band)),
                        Some(w) => time_link(h, &at, band, w.rssi, w.rate),
                    }
                }
            };
            results.push(one);
        }
        // No band answered, or no other band could be timed: back to exactly what the setting said. Otherwise the
        // winner is pinned, also when it is the band it started on, so Windows can't leave it later.
        let best = pick(&results);
        let rivals = results[1..].iter().any(|r| r.ok);
        let keep = match best {
            Some(p) if p.band != results[0].band || rivals => set.value(&p.band).unwrap_or(&set.now),
            _ => &set.now,
        };
        let bad = steps.set(set, keep).err();
        if bad.is_none() {
            steps.wifi_up();
        }
        let _ = steps.say("done");
        steps.until(Duration::from_secs(5), Duration::from_millis(250), || ended().then_some(()));
        let changed = bad.is_none() && *keep != set.now;
        let all: Vec<String> = results.iter().map(line).collect();
        let end = match (&bad, best) {
            (Some(e), _) => format!("The card couldn't be set at the end ({e}). Check \"{}\" in the Wi-Fi card's Advanced settings.", set.name),
            (None, None) => format!("None of them answered well, so the setting is back to \"{}\".", set.now),
            (None, Some(p)) if changed => format!("{} GHz is best, so the card's \"{}\" now says \"{keep}\". Put it back undoes that.", p.band, set.name),
            (None, Some(p)) => format!("{} GHz is best, and it was already in use, so nothing changed.", p.band),
        };
        let before = if was["setting"] == set.name.as_str() && was["adapter"] == see.adapter.as_str() { was["value"].clone() } else { json!(set.now) };
        Outcome {
            ok: bad.is_none(),
            changed,
            text: format!("The trip to {name} was timed on each band. {}. {end}{skipped}", all.join(". ")),
            keep: changed.then(|| json!({ "adapter": see.adapter, "setting": set.name, "value": before })),
            log: format!("Wi-Fi calibrated (your click): {}; {}", all.join("; "), if changed { format!("set to \"{keep}\"") } else { "nothing changed".into() }),
        }
    })
}

/// Put it back: the setting as it was before the first calibration. One Windows prompt.
pub fn put_back(h: &dyn Host, was: &Value) -> Outcome {
    let of = |k: &str| js::string_or_empty(was.get(k));
    if h.platform() != "win32" || of("adapter").is_empty() || of("setting").is_empty() {
        return stop("There is no calibration to undo.");
    }
    let r = powershell(h, &elevate(&format!("Set-NetAdapterAdvancedProperty -Name {} -DisplayName {} -DisplayValue {} -ErrorAction Stop", quoted(&of("adapter")), quoted(&of("setting")), quoted(&of("value")))), LOOK);
    if !out(&r).0 {
        return stop(if declined(&r) { "The Windows prompt was declined, so nothing changed." } else { "Windows didn't change the setting." });
    }
    Outcome {
        ok: true,
        text: format!("The card's \"{}\" says \"{}\" again.", of("setting"), of("value")),
        keep: Some(Value::Null),
        log: format!("Wi-Fi band setting put back (your click): \"{}\" = \"{}\"", of("setting"), of("value")),
        ..Outcome::default()
    }
}

// ---------------------------------------------------------------- the routes

struct Here<'a>(&'a Brain);

impl Host for Here<'_> {
    fn platform(&self) -> &str {
        &self.0.machine.platform
    }
    fn run(&self, exe: &str, args: &[&str], timeout: Duration) -> Result<Ran, String> {
        self.0.outside.start(exe, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), &self.0.machine.env, &[], timeout)
    }
    fn trip(&self, at: &str) -> Option<f64> {
        // A refused connection is still a trip there and back.
        let t0 = Instant::now();
        match std::net::TcpStream::connect_timeout(&at.parse().ok()?, Duration::from_millis(1500)) {
            Ok(_) => Some(t0.elapsed().as_secs_f64() * 1000.0),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Some(t0.elapsed().as_secs_f64() * 1000.0),
            Err(_) => None,
        }
    }
}

const ELSEWHERE: &str = "The Wi-Fi can only be calibrated on the computer it belongs to.";

/// GET /api/share-brains/wifi (Check).
pub fn get_wifi(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, ELSEWHERE);
    }
    Reply::ok(match view(&Here(b)) {
        Ok(v) => json!({ "ok": true, "text": says(&v) }),
        Err(e) => json!({ "ok": false, "text": e }),
    })
}

/// POST /api/share-brains/wifi { calibrate } or { putBack }.
pub fn post_wifi(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, ELSEWHERE);
    }
    let asked = |k: &str| c.body.as_ref().is_some_and(|x| x[k] == json!(true));
    let was = || mesh::wifi_was(b).unwrap_or(Value::Null);
    if !asked("putBack") && !asked("calibrate") {
        return Reply::err(400, "Nothing asked.");
    }
    static RUNNING: AtomicBool = AtomicBool::new(false);
    struct Free;
    impl Drop for Free {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let answer = |o: &Outcome| Reply::ok(json!({ "ok": o.ok, "text": o.text, "changed": o.changed, "wifiWas": !was().is_null() }));
    if RUNNING.swap(true, Ordering::SeqCst) {
        return answer(&stop("A calibration is already running."));
    }
    let _free = Free;
    let o = if asked("putBack") {
        put_back(&Here(b), &was())
    } else {
        // Each try drops the Wi-Fi for a few seconds, which would cut a model that runs across a shared card.
        if b.cards.get().is_some_and(|c| c.lender.lending()) || b.agent.get().is_some_and(|d| d.link().spread_now()) {
            return answer(&stop("A graphics card is being shared right now, and calibrating drops the Wi-Fi for a few seconds at each try. Unload that model first, then press Calibrate."));
        }
        let link = b.mesh_link();
        b.lenders.hello_all(&link, false);
        let target = link.devices().iter().find_map(|d| link.home_door(d).map(|at| (at, d.label().to_string())));
        calibrate(&Here(b), &b.home.data_dir, target, &was())
    };
    if let Some(k) = &o.keep {
        if let Err(e) = mesh::save_wifi_was(b, k) {
            return answer(&stop(format!("{} Settings couldn't be saved, so Put it back won't be offered ({e}).", o.text)));
        }
    }
    if !o.log.is_empty() {
        crate::logbook::log(&b.cfg(), "bob-net", &o.log);
    }
    answer(&o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const IFACE: &str = "    Name                   : Wi-Fi\r\n    SSID                   : Home\r\n    BSSID                  : aa:bb:cc:dd:ee:ff\r\n    Band                   : 2.4 GHz\r\n    Channel                : 6\r\n    Receive rate (Mbps)    : 144\r\n    Transmit rate (Mbps)   : 130\r\n    Signal                 : 84%\r\n";
    const NETS: &str = "SSID 1 : Other\r\n    BSSID 1 : 1\r\n         Signal : 99%\r\n         Channel : 40\r\nSSID 2 : Home\r\n    BSSID 1                 : aa\r\n         Signal             : 84%\r\n         Band               : 2.4 GHz\r\n         Channel            : 6\r\n    BSSID 2                 : bb\r\n         Signal             : 70%\r\n         Channel            : 44\r\n    BSSID 3                 : cc\r\n         Signal             : 40%\r\n         Band               : 6 GHz\r\n";

    fn props() -> Value {
        json!([{ "DisplayName": "Channel Width for 5GHz", "DisplayValue": "Auto", "ValidDisplayValues": ["20 MHz", "Auto"] },
            { "DisplayName": "Preferred Band", "DisplayValue": "1. No Preference", "ValidDisplayValues": ["1. No Preference", "2. Prefer 2.4GHz band", "3. Prefer 5GHz band", "4. Prefer 6GHz band"] }])
    }

    #[test]
    fn windows_answers_are_read_by_their_shape() {
        let w = interfaces(IFACE).unwrap();
        assert_eq!((w.ssid.as_str(), w.band.as_str(), w.channel, w.rssi, w.rate), ("Home", "2.4", 6, Some(-58), 144));
        let german = interfaces("  SSID : Heim\n  Kanal : 44\n  Signal : 60%\n").unwrap();
        assert_eq!((german.band.as_str(), german.rssi), ("5", Some(-70)));
        assert_eq!(interfaces("There is 1 interface on the system:\n State : disconnected\n"), None);
        let o: Vec<(String, i64)> = networks(NETS, "Home").into_iter().map(|o| (o.band, o.dbm)).collect();
        assert_eq!(o, [("2.4".into(), -58), ("5".into(), -65), ("6".into(), -80)]);
        let s = band_setting(&props()).unwrap();
        assert_eq!((s.name.as_str(), s.value("5").unwrap().as_str(), s.values.len()), ("Preferred Band", "3. Prefer 5GHz band", 4));
        assert_eq!(band_setting(&json!([{ "DisplayName": "Band", "ValidDisplayValues": ["5 GHz"] }])), None);
        assert_eq!(["2.4 GHz only", "802.11a (5.2G)", "Prefer 6GHz", "Auto", "On"].map(band_of_value), ["2.4", "5", "6", "any", ""]);
    }

    fn t(band: &str, median: f64, worst: f64, rssi: i64, rate: u32) -> Timed {
        Timed { band: band.into(), ok: true, rssi: Some(rssi), rate, n: 30, median: Some(median), worst, ..Timed::default() }
    }

    #[test]
    fn the_quickest_strong_band_wins() {
        assert_eq!(pick(&[t("2.4", 12.0, 80.0, -50, 144), t("5", 3.0, 8.0, -60, 866)]).unwrap().band, "5");
        assert_eq!(pick(&[t("5", 3.0, 8.0, -60, 866), t("6", 2.0, 4.0, -80, 2400)]).unwrap().band, "5", "a weak band isn't picked while a stronger one works");
        assert_eq!(pick(&[t("5", 3.0, 8.0, -60, 866), t("6", 3.2, 8.0, -60, 2400)]).unwrap().band, "6", "as quick: the faster link");
        assert_eq!(pick(&[t("5", 3.0, 8.0, -85, 866), t("2.4", 9.0, 8.0, -75, 72)]).unwrap().band, "2.4", "all weak: the strongest");
        assert_eq!(pick(&[Timed { lost: 7, ..t("5", 3.0, 8.0, -60, 866) }]), None);
    }

    /// A Windows computer whose elevated helper is played here: it reads the step files as the script would.
    struct Fake {
        now: Mutex<String>,
        dir: PathBuf,
        prompt: bool,
        set: Mutex<Vec<String>>,
    }

    impl Host for Fake {
        fn platform(&self) -> &str {
            "win32"
        }
        fn sleep(&self, d: Duration) {
            std::thread::sleep(d.min(Duration::from_millis(2)));
        }
        fn trip(&self, at: &str) -> Option<f64> {
            assert_eq!(at, "192.168.1.9:7777");
            Some(if *self.now.lock().unwrap() == "5" { 2.5 } else { 14.0 })
        }
        fn run(&self, exe: &str, args: &[&str], _: Duration) -> Result<Ran, String> {
            let say = |s: String| Ok(Ran { code: Some(0), stdout: s.into_bytes(), stderr: vec![] });
            if exe == "netsh" {
                return say(if args[2] == "interfaces" { IFACE.replace("2.4 GHz", &format!("{} GHz", self.now.lock().unwrap())) } else { NETS.into() });
            }
            if args[3].starts_with("$a = ") {
                return say(json!({ "name": "Wi-Fi", "gateway": "192.168.1.1", "props": props() }).to_string());
            }
            assert!(args[3].contains("-Verb RunAs"));
            if !self.prompt {
                return Ok(Ran { code: Some(1), stdout: vec![], stderr: b"The operation was canceled by the user.".to_vec() });
            }
            let Some(dir) = std::fs::read_dir(&self.dir).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("wifi-calibrate-")) else { return say(String::new()) };
            std::fs::write(dir.join("ready"), "1").unwrap();
            for _ in 0..5000 {
                let f = dir.join("step");
                if let Ok(t) = std::fs::read_to_string(&f) {
                    let _ = std::fs::remove_file(&f);
                    if t == "done" {
                        break;
                    }
                    let (turn, i) = t.split_once(' ').unwrap();
                    let v = &band_setting(&props()).unwrap().values[i.parse::<usize>().unwrap()];
                    let b = band_of_value(v);
                    *self.now.lock().unwrap() = if b == "any" { "2.4".into() } else { b.into() };
                    self.set.lock().unwrap().push(v.clone());
                    std::fs::write(dir.join(format!("ack{turn}")), "1\r\n").unwrap();
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            say(String::new())
        }
    }

    fn fake(name: &str, prompt: bool) -> Fake {
        let dir = std::env::temp_dir().join(format!("ls-wifi-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Fake { now: Mutex::new("2.4".into()), dir, prompt, set: Mutex::default() }
    }

    #[test]
    fn calibrate_tries_the_strong_band_keeps_the_faster_and_can_undo_it() {
        let f = fake("go", true);
        let to = || Some(("192.168.1.9:7777".to_string(), "Den".to_string()));
        let o = calibrate(&f, &f.dir, to(), &Value::Null);
        assert!(o.ok && o.changed, "{o:?}");
        assert_eq!(*f.set.lock().unwrap(), ["3. Prefer 5GHz band", "3. Prefer 5GHz band"]);
        assert!(o.text.contains("5 GHz is best") && o.text.contains("6 GHz is too weak here to try (about -80 dBm)."), "{}", o.text);
        assert_eq!(o.keep, Some(json!({ "adapter": "Wi-Fi", "setting": "Preferred Band", "value": "1. No Preference" })));
        assert_eq!(std::fs::read_dir(&f.dir).unwrap().count(), 0, "the step files are gone");
        // Undone in one prompt; a second calibration keeps the first original value.
        assert_eq!(put_back(&f, &o.keep.unwrap()).keep, Some(Value::Null));
        assert!(!put_back(&f, &Value::Null).ok);
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[test]
    fn a_declined_prompt_changes_nothing() {
        let f = fake("no", false);
        let o = calibrate(&f, &f.dir, Some(("192.168.1.9:7777".into(), "Den".into())), &Value::Null);
        assert_eq!((o.ok, o.text.as_str(), o.keep), (false, "The Windows prompt was declined, so nothing changed.", None));
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[test]
    fn names_can_not_leave_their_quotes() {
        let s = Setting { name: "Band'; calc; '".into(), now: "a".into(), choices: vec![], values: vec!["a".into(), "b'c".into()] };
        let w = worker_script("Wi-Fi", &s, Path::new("C:/d"));
        assert!(w.starts_with("$d = 'C:/d'; $n = 'Wi-Fi'; $s = 'Band''; calc; '''; $v = @('a', 'b''c')"), "{w}");
    }
}
