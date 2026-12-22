// Speed and this PC: GET /api/speed-log (speed-log.js, the Speed history graph), GET /api/speed-test (speed-test.js,
// the last results of "Test Bob's speed") and GET /api/pc-check (pc-check.js, "Check this PC": a few things that make
// Bob slower, with plain steps to fix them). They only read: speed-log.json and speed-tests.json in Bob's data folder,
// and what Windows' hardware lists and nvidia-smi say (through `Outside`, so tests pass their own answers).
//
// Node's own state: whether a speed test runs now (brain.speedTesting) and the process ids of Bob's own engine and
// painter, which Check this PC leaves out of "other apps on the graphics card". Rust gives what Node gives with
// nothing running (cut-over, PORT.md).

use crate::js::{self, get, truthy};
use crate::outside::Outside;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::time::Duration;

fn data_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["dataDir"].as_str().unwrap_or(""))
}

// ---------------------------------------------------------------- speed-log.js

pub const SLOWER: f64 = 0.85;

/// readSpeedLog: the rows with a day, a brain and at least one reply.
pub fn read_speed_log(cfg: &Value) -> Vec<Value> {
    match js::read_json_strict(&data_dir(cfg).join("speed-log.json")) {
        Some(Value::Array(rows)) => rows.into_iter().filter(|r| truthy(Some(r)) && truthy(get(r, "day")) && truthy(get(r, "model")) && js::number(get(r, "n")) > 0.0).collect(),
        _ => vec![],
    }
}

/// JavaScript's < on two values of the kinds a day is written as.
fn js_less(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.encode_utf16().lt(y.encode_utf16()),
        _ => js::number(Some(a)) < js::number(Some(b)),
    }
}

fn r1(x: f64) -> f64 {
    js::round(x * 10.0) / 10.0
}

/// speedSeries: per brain, its days in order with the average words a second, where the engine changed, and the
/// engine after which it got 15% or more slower.
pub fn speed_series(rows: &[Value]) -> Vec<Value> {
    let mut sorted: Vec<&Value> = rows.iter().collect();
    // Array.prototype.sort is stable; the comparator says -1, 1 or 0.
    sorted.sort_by(|a, b| {
        let (x, y) = (&a["day"], &b["day"]);
        if js_less(x, y) {
            std::cmp::Ordering::Less
        } else if js_less(y, x) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    // Each point with its average and count as numbers (NaN stays NaN in the sums, as in Node).
    type Point = (Value, f64, f64);
    let mut brains: Vec<(Value, Vec<Point>)> = Vec::new();
    for r in sorted {
        let model = r["model"].clone();
        let n = js::number(get(r, "n"));
        let avg = r1(js::number(get(r, "sum")) / n);
        let point = json!({
            "day": r["day"],
            "engine": if truthy(get(r, "engine")) { r["engine"].clone() } else { json!("") },
            "avg": js::num(avg),
            "n": r["n"],
        });
        match brains.iter_mut().find(|(m, _)| *m == model) {
            Some((_, p)) => p.push((point, avg, n)),
            None => brains.push((model, vec![(point, avg, n)])),
        }
    }
    brains
        .into_iter()
        .map(|(model, points)| {
            // { engine, sum, n, from }
            let mut by: Vec<(Value, f64, f64, Value)> = Vec::new();
            for (p, avg, n) in &points {
                let (avg, n) = (*avg, *n);
                match by.last_mut() {
                    Some(last) if last.0 == p["engine"] => {
                        last.1 += avg * n;
                        last.2 += n;
                    }
                    _ => by.push((p["engine"].clone(), avg * n, n, p["day"].clone())),
                }
            }
            let mut slower = Value::Null;
            for i in 1..by.len() {
                let before = by[i - 1].1 / by[i - 1].2;
                let after = by[i].1 / by[i].2;
                if before > 0.0 && after < before * SLOWER {
                    slower = json!({ "engine": by[i].0, "from": by[i - 1].0, "before": js::num(r1(before)), "after": js::num(r1(after)), "day": by[i].3 });
                }
            }
            let changes: Vec<Value> = by.iter().skip(1).map(|e| json!({ "day": e.3, "engine": e.0 })).collect();
            let points: Vec<Value> = points.into_iter().map(|(p, _, _)| p).collect();
            json!({ "model": model, "points": points, "changes": changes, "slower": slower })
        })
        .collect()
}

/// GET /api/speed-log.
pub fn speed_log(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    Reply::ok(json!({ "on": cfg["speedLog"] == true, "brains": speed_series(&read_speed_log(&cfg)) }))
}

// ---------------------------------------------------------------- speed-test.js

/// speedHistory: the last 20 speed test results (`JSON.parse(...).slice(-20)`, [] when it can't be read).
pub fn speed_history(cfg: &Value) -> Value {
    match js::read_json_strict(&data_dir(cfg).join("speed-tests.json")) {
        Some(Value::Array(a)) => {
            let from = a.len().saturating_sub(20);
            Value::Array(a[from..].to_vec())
        }
        Some(Value::String(s)) => {
            let u: Vec<u16> = s.encode_utf16().collect();
            let from = u.len().saturating_sub(20);
            Value::String(String::from_utf16_lossy(&u[from..]))
        }
        _ => json!([]),
    }
}

/// GET /api/speed-test: the history, and no test running (Node's brain.speedTesting).
pub fn speed_test(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(json!({ "history": speed_history(&b.cfg()), "running": false }))
}

// ---------------------------------------------------------------- pc-check.js

/// The read-only PowerShell query: memory sticks, battery, video controllers, the drive holding Bob's models, and
/// Smart App Control's state.
pub fn ps_query(drive: &str) -> String {
    format!(
        "$ErrorActionPreference='SilentlyContinue'
$m = @(Get-CimInstance Win32_PhysicalMemory | ForEach-Object {{ @{{ speed = $_.Speed; configured = $_.ConfiguredClockSpeed; part = [string]$_.PartNumber; gb = [math]::Round($_.Capacity / 1GB) }} }})
$b = @(Get-CimInstance Win32_Battery | ForEach-Object {{ @{{ status = $_.BatteryStatus }} }})
$v = @(Get-CimInstance Win32_VideoController | ForEach-Object {{ @{{ name = $_.Name; date = $_.DriverDate.ToString('yyyy-MM-dd'); vendor = [string]$_.AdapterCompatibility }} }})
$d = $null
$p = Get-Partition -DriveLetter '{drive}'
if ($p) {{ $k = Get-Disk -Number $p.DiskNumber; $pd = Get-PhysicalDisk | Where-Object {{ $_.DeviceId -eq [string]$k.Number }} | Select-Object -First 1; $d = @{{ media = [string]$pd.MediaType; bus = [string]$k.BusType }} }}
$sac = (Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\CI\\Policy' -Name VerifiedAndReputablePolicyState).VerifiedAndReputablePolicyState
@{{ memory = $m; battery = $b; video = $v; disk = $d; sac = $sac }} | ConvertTo-Json -Depth 4 -Compress"
    )
}

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).unwrap()
}
fn names_of(v: &Value) -> String {
    format!("{} {}", if truthy(get(v, "name")) { js::string(get(v, "name")) } else { String::new() }, if truthy(get(v, "vendor")) { js::string(get(v, "vendor")) } else { String::new() })
}
fn is_nvidia(v: &Value) -> bool {
    re("(?i)nvidia").is_match(&names_of(v))
}
fn is_amd(v: &Value) -> bool {
    re(r"(?i)(?-u:\b)amd(?-u:\b)|radeon|advanced micro devices").is_match(&names_of(v))
}
fn is_intel(v: &Value) -> bool {
    re("(?i)intel").is_match(&names_of(v))
}

/// path.basename: Windows splits at either slash, other systems at / only.
fn base_name(p: &str, platform: &str) -> String {
    if platform == "win32" {
        p.rsplit(['/', '\\']).next().unwrap_or("").to_string()
    } else {
        p.rsplit('/').next().unwrap_or("").to_string()
    }
}

/// gatherFacts: what Windows' lists (on Windows) and nvidia-smi say. `bob_pids` are Bob's own engine and painter,
/// left out of the other apps on the card.
pub fn gather_facts(cfg: &Value, platform: &str, bob_pids: &[u64], out: &dyn Outside) -> Value {
    let mut facts = Map::new();
    facts.insert("platform".into(), json!(platform));
    if platform == "win32" {
        let dir = match js::at(cfg, &["llamacpp", "ollamaModelsDir"]) {
            Some(v) if truthy(Some(v)) => js::string(Some(v)),
            _ => {
                let agent = cfg.get("agentDir").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "C:\\".into());
                format!("{}\\models", agent.trim_end_matches(['\\', '/']))
            }
        };
        let b = dir.as_bytes();
        let drive = if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' { (b[0] as char).to_ascii_uppercase().to_string() } else { "C".into() };
        let said = out.run("powershell.exe", &["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), ps_query(&drive)], Duration::from_secs(30));
        if let Some(Value::Object(o)) = said.and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
            for (k, v) in o {
                facts.insert(k, v);
            }
        }
        facts.insert("drive".into(), json!(drive));
    }
    let video = facts.get("video").cloned().unwrap_or(Value::Null);
    let listed = video.as_array().is_some_and(|a| !a.is_empty());
    let ask = !listed || video.as_array().is_some_and(|a| a.iter().any(is_nvidia));
    let smi = |args: &[&str]| out.run("nvidia-smi", &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Duration::from_secs(15));
    if let Some(gpu) = ask.then(|| smi(&["--query-gpu=name,driver_version,memory.used,memory.total", "--format=csv,noheader,nounits"])).flatten() {
        let first = gpu.split('\n').next().unwrap_or("").trim_end_matches('\r');
        let f: Vec<String> = first.split(',').map(|x| js::trim(x).to_string()).collect();
        let at = |i: usize| f.get(i).cloned();
        let n = |i: usize| at(i).map(|s| js::str_number(&s)).unwrap_or(f64::NAN);
        let apps = smi(&["--query-compute-apps=pid,process_name,used_memory", "--format=csv,noheader,nounits"]).unwrap_or_default();
        let apps: Vec<Value> = apps
            .split('\n')
            .map(|l| l.trim_end_matches('\r').split(',').map(|x| js::trim(x).to_string()).collect::<Vec<_>>())
            .filter(|r| r.len() >= 3 && { let p = js::str_number(&r[0]); p.is_finite() && p != 0.0 })
            .map(|r| (js::str_number(&r[0]), base_name(&r[1], platform), js::str_number(&r[2]) / 1024.0))
            .filter(|(pid, _, gb)| !bob_pids.iter().any(|b| *b as f64 == *pid) && *gb > 0.0)
            .map(|(pid, name, gb)| json!({ "pid": js::num(pid), "name": name, "gb": gb }))
            .collect();
        facts.insert("nvidia".into(), json!({ "name": at(0), "driver": at(1), "usedGB": n(2) / 1024.0, "totalGB": n(3) / 1024.0, "apps": apps }));
    }
    Value::Object(facts)
}

/// Number.prototype.toFixed(1): the nearer tenth, the larger one on an exact tie.
fn to_fixed1(n: f64) -> String {
    let t = n * 10.0;
    let r = if (t - t.floor() - 0.5).abs() == 0.0 { t.floor() + 1.0 } else { t.round() };
    format!("{:.1}", r / 10.0)
}

fn gb(n: f64) -> String {
    if n >= 10.0 {
        format!("{} GB", js::num_text(js::round(n)))
    } else {
        format!("{} GB", to_fixed1(n))
    }
}

/// ratedSpeed: the memory's rated speed, often only in its part number (UD5-6000, F5-6000J3038F16G).
pub fn rated_speed(part: &str) -> f64 {
    let hits: Vec<f64> = re(r"[0-9]{4}").find_iter(part).map(|m| m.as_str().parse::<f64>().unwrap()).collect();
    let ok: Vec<f64> = hits.into_iter().filter(|x| (*x >= 2400.0 && *x <= 9600.0 && x % 100.0 == 0.0) || [2666.0, 2933.0, 3466.0, 3733.0].contains(x)).collect();
    ok.into_iter().fold(0.0, f64::max)
}

/// Date.parse of a driver date ("2025-01-15"): milliseconds, or NaN.
fn date_ms(s: &str) -> f64 {
    let p: Vec<&str> = s.split('-').collect();
    let ok = p.len() == 3 && p[0].len() == 4 && p[1].len() == 2 && p[2].len() == 2 && p.iter().all(|x| x.bytes().all(|b| b.is_ascii_digit()));
    if !ok {
        return f64::NAN;
    }
    let (y, m, d): (i64, i64, i64) = (p[0].parse().unwrap(), p[1].parse().unwrap(), p[2].parse().unwrap());
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return f64::NAN;
    }
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    ((era * 146097 + doe - 719468) * 86400000) as f64
}

fn plain(n: &str) -> String {
    let a = re(r"(?i)\s*\((?:R|TM|C)\)\s*").replace_all(n, " ");
    js::trim(&re(r"\s+").replace_all(&a, " ")).to_string()
}

fn list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a.iter().filter(|x| truthy(Some(x))).cloned().collect(),
        _ => vec![],
    }
}

/// tipsFrom: facts -> { tips: [{ id, level, title, why, steps }], fine: [text] }. `today_ms` is now.
pub fn tips_from(facts: &Value, today_ms: f64) -> Value {
    let mut tips: Vec<Value> = Vec::new();
    let mut fine: Vec<String> = Vec::new();
    let mem = list(get(facts, "memory"));
    if !mem.is_empty() {
        let n0 = |v: Option<&Value>| {
            let x = js::number(v);
            if x.is_nan() {
                0.0
            } else {
                x
            }
        };
        let now = mem.iter().map(|m| { let c = n0(get(m, "configured")); if c != 0.0 { c } else { n0(get(m, "speed")) } }).fold(f64::INFINITY, f64::min);
        let rated = mem.iter().map(|m| rated_speed(&if truthy(get(m, "part")) { js::string(get(m, "part")) } else { String::new() }).max(n0(get(m, "speed")))).fold(0.0, f64::max);
        if now != 0.0 && rated > now + 200.0 {
            tips.push(json!({ "id": "memory-speed", "level": "fix", "title": format!("Your memory runs at {} MT/s, but it's rated for {}", js::num_text(now), js::num_text(rated)),
                "why": "Faster memory makes Bob quicker when he works on the processor or a brain doesn't fit the graphics card.",
                "steps": ["This is a BIOS setting (EXPO on AMD boards, XMP on Intel boards). Bob can't change it.", "Restart this replicant matrix and open the BIOS (usually by pressing Delete or F2 while it starts).", "Turn on the memory profile: EXPO on AMD boards, XMP on Intel boards.", "Save and restart. If this replicant matrix won't start, the BIOS goes back to the old setting on its own after a few tries."] }));
        } else if now != 0.0 {
            let tail = if rated > now { "" } else if rated != 0.0 { " (its rated speed)" } else { "" };
            fine.push(format!("Memory runs at {} MT/s{tail}.", js::num_text(now)));
        }
    }
    let bat = list(get(facts, "battery"));
    if bat.iter().any(|b| js::number(get(b, "status")) == 1.0) {
        tips.push(json!({ "id": "battery", "level": "fix", "title": "This laptop is running on battery", "why": "On battery, Windows and the graphics card slow down a lot to save power.",
            "steps": ["Plug in the charger.", "This is a Windows setting. Bob can't change it. In Windows Settings, open System, then Power & battery, and set Power mode to Best performance."] }));
    }
    let video: Vec<Value> = match get(facts, "video") {
        Some(Value::Array(a)) => a.clone(),
        _ => vec![],
    };
    let nv = video.iter().find(|v| is_nvidia(v));
    if let Some(date) = nv.and_then(|v| get(v, "date")).filter(|d| truthy(Some(d))) {
        let date = js::string(Some(date));
        let days = ((today_ms - date_ms(&date)) / 86400000.0).floor();
        if days > 180.0 {
            tips.push(json!({ "id": "driver", "level": "fix", "title": format!("Your NVIDIA driver is {} months old", js::num_text(js::round(days / 30.0))), "why": "Newer drivers often run AI engines faster and fix memory problems.",
                "steps": ["This is a driver update. Bob can't change it.", "Open the NVIDIA app (or GeForce Experience), go to Drivers, and install the latest Game Ready or Studio driver."] }));
        } else {
            fine.push(format!("NVIDIA driver is recent ({date})."));
        }
    }
    let amd = video.iter().find(|v| is_amd(v));
    let name = |v: &Value| if truthy(get(v, "name")) { js::string(get(v, "name")) } else { String::new() };
    if let Some(a) = amd {
        let n = plain(&name(a));
        fine.push(format!("AMD graphics found: {}.", if n.is_empty() { "AMD Radeon Graphics".into() } else { n }));
    }
    if amd.is_none() && nv.is_none() {
        if let Some(i) = video.iter().find(|v| is_intel(v)) {
            let n = plain(&name(i));
            fine.push(format!("Intel graphics found: {}.", if n.is_empty() { "Intel Graphics".into() } else { n }));
        }
    }
    if let Some(d) = get(facts, "disk").filter(|d| truthy(Some(d))) {
        let media = js::string(get(d, "media"));
        let bus = js::string(get(d, "bus"));
        let drive = js::string(get(facts, "drive"));
        let usb = re("(?i)usb").is_match(&bus);
        if re("(?i)hdd").is_match(&media) || usb {
            tips.push(json!({ "id": "disk", "level": "fix", "title": format!("Bob's models are on a {} ({drive}:)", if usb { "USB drive" } else { "hard drive" }), "why": "Brains load from disk each time Bob wakes, so a slow drive adds many seconds to every first reply.",
                "steps": ["Move the models folder to your fastest drive (an SSD inside this replicant matrix).", "In Bob, open Settings, and point Bob at the new folder."] }));
        } else if truthy(get(d, "media")) {
            fine.push(format!("Models are on a fast drive ({drive}:)."));
        }
    }
    if let Some(n) = get(facts, "nvidia").filter(|n| truthy(Some(n))) {
        let others: Vec<&Value> = n["apps"].as_array().map(|a| a.iter().filter(|x| js::number(get(x, "gb")) >= 0.5).collect()).unwrap_or_default();
        let total: f64 = others.iter().map(|a| js::number(get(a, "gb"))).sum();
        if total >= 1.5 {
            let list: Vec<String> = others.iter().map(|a| format!("{} ({})", js::string(get(a, "name")), gb(js::number(get(a, "gb"))))).collect();
            tips.push(json!({ "id": "card-busy", "level": "fix", "title": format!("Other apps hold {} of graphics memory", gb(total)), "why": "Bob has less room on the graphics card, so his brains spill into RAM and answer slower.",
                "steps": [format!("Close what you don't need before a big job: {}.", list.join(", ")), "Browsers, Parsec and paused games also use some graphics memory."] }));
        } else {
            fine.push(format!("Graphics card: {}, nothing big running alongside Bob.", gb(js::number(get(n, "totalGB")))));
        }
        tips.push(json!({ "id": "sysmem-fallback", "level": "optional", "title": "Optional: stop the graphics card from quietly borrowing RAM", "why": "When a brain doesn't quite fit, the driver borrows RAM and Bob slows down without saying why. With this setting, it fails clearly instead, and Bob makes it fit.",
            "steps": ["This is a driver setting. Bob can't change it.", "Right-click the desktop and open NVIDIA Control Panel.", "Go to Manage 3D settings, then Global Settings.", "Set \"CUDA - Sysmem Fallback Policy\" to \"Prefer No Sysmem Fallback\" and click Apply."] }));
    }
    let sac = match get(facts, "sac") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        v => Some(js::number(v)),
    };
    if sac == Some(1.0) || sac == Some(2.0) {
        let on = sac == Some(1.0);
        tips.push(json!({ "id": "smart-app-control", "level": "optional", "title": if on { "Windows Smart App Control is on" } else { "Windows Smart App Control is in its trial mode" },
            "why": format!("{} program files Windows hasn't seen before unless they're signed, and some of Bob's engines aren't signed yet. Bob tries each new engine before using it and keeps the old one if Windows says no, so nothing breaks.", if on { "It stops" } else { "Windows can turn it on by itself later. Then it stops" }),
            "steps": ["You don't need to do anything. Bob never changes this setting.", "It's in Windows Security, App & browser control, Smart App Control. Turning it off is your choice: it protects this replicant matrix from unknown programs."] }));
    } else if sac == Some(0.0) {
        fine.push("Smart App Control is off, so Windows won't stop Bob's unsigned engines.".into());
    }
    json!({ "tips": tips, "fine": fine })
}

/// GET /api/pc-check. Bob's own engine and painter aren't known here until the cut-over, so none are left out.
pub fn pc_check(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let facts = gather_facts(&cfg, &b.machine.platform, &[], b.outside.as_ref());
    let mut v = tips_from(&facts, js::now_ms());
    js::normalize(&mut v);
    Reply::ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::WebReply;
    use std::sync::Mutex;

    struct Fake {
        said: Vec<(&'static str, Option<String>)>,
        asked: Mutex<Vec<String>>,
    }
    impl Outside for Fake {
        fn run(&self, file: &str, args: &[String], _t: Duration) -> Option<String> {
            let line = format!("{file} {}", args.first().cloned().unwrap_or_default());
            self.asked.lock().unwrap().push(line.clone());
            self.said.iter().find(|(k, _)| line.contains(k)).and_then(|(_, v)| v.clone())
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
            Err("no network in tests".into())
        }
    }

    const DAY: f64 = 86400000.0;

    #[test]
    fn a_windows_pc_gets_its_tips() {
        let win = json!({ "memory": [{ "speed": 4800, "configured": 4800, "part": "F5-6000J3038F16G", "gb": 16 }, { "speed": 4800, "configured": 4800, "part": "F5-6000J3038F16G", "gb": 16 }],
            "battery": [{ "status": 2 }], "video": [{ "name": "NVIDIA GeForce RTX 4080", "date": "2025-01-15", "vendor": "NVIDIA" }, { "name": "AMD Radeon(TM) Graphics", "date": "2025-03-01", "vendor": "Advanced Micro Devices, Inc." }],
            "disk": { "media": "HDD", "bus": "SATA" }, "sac": 2 });
        let fake = Fake {
            said: vec![
                ("powershell.exe", Some(win.to_string())),
                ("--query-gpu", Some("NVIDIA GeForce RTX 4080, 566.36, 3100, 16376\r\n".into())),
                ("--query-compute-apps", Some("4120, C:\\Program Files\\Parsec\\parsecd.exe, 812\r\n9001, C:\\Bob\\llama-server.exe, 9000\r\n77, C:\\Games\\game.exe, 1100\r\n".into())),
            ],
            asked: Mutex::new(vec![]),
        };
        let cfg = json!({ "agentDir": "D:\\Bob" });
        let facts = gather_facts(&cfg, "win32", &[9001], &fake);
        assert_eq!(facts["drive"], "D");
        assert_eq!(facts["nvidia"]["apps"].as_array().unwrap().len(), 2);
        let t = tips_from(&facts, date_ms("2025-12-01") + DAY / 2.0);
        let ids: Vec<&str> = t["tips"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["memory-speed", "driver", "disk", "card-busy", "sysmem-fallback", "smart-app-control"]);
        assert_eq!(t["tips"][0]["title"], "Your memory runs at 4800 MT/s, but it's rated for 6000");
        assert_eq!(t["tips"][1]["title"], "Your NVIDIA driver is 11 months old");
        assert_eq!(t["tips"][2]["title"], "Bob's models are on a hard drive (D:)");
        assert_eq!(t["tips"][3]["title"], "Other apps hold 1.9 GB of graphics memory");
        assert_eq!(t["tips"][3]["steps"][0], "Close what you don't need before a big job: parsecd.exe (0.8 GB), game.exe (1.1 GB).");
        assert_eq!(t["tips"][5]["title"], "Windows Smart App Control is in its trial mode");
        assert_eq!(t["fine"], json!(["AMD graphics found: AMD Radeon Graphics."]));
    }

    #[test]
    fn linux_without_a_card_says_nothing_and_quiet_cards_are_fine() {
        let none = Fake { said: vec![], asked: Mutex::new(vec![]) };
        let facts = gather_facts(&json!({}), "linux", &[], &none);
        assert_eq!(facts, json!({ "platform": "linux" }));
        assert_eq!(*none.asked.lock().unwrap(), vec!["nvidia-smi --query-gpu=name,driver_version,memory.used,memory.total".to_string()]);
        assert_eq!(tips_from(&facts, 0.0), json!({ "tips": [], "fine": [] }));
        let card = Fake { said: vec![("--query-gpu", Some("NVIDIA RTX A2000, 550.1, 100, 6144\n".into())), ("--query-compute-apps", Some(String::new()))], asked: Mutex::new(vec![]) };
        let t = tips_from(&gather_facts(&json!({}), "linux", &[], &card), 0.0);
        assert_eq!(t["fine"], json!(["Graphics card: 6.0 GB, nothing big running alongside Bob."]));
        let t = tips_from(&json!({ "memory": [{ "speed": 3200, "configured": 3200, "part": "CMK32GX4M2E3200C16" }], "video": [{ "name": "Intel(R) Iris(R) Xe Graphics", "vendor": "Intel Corporation" }], "disk": { "media": "SSD", "bus": "NVMe" }, "drive": "C", "sac": 0 }), 0.0);
        assert_eq!(t["fine"], json!(["Memory runs at 3200 MT/s (its rated speed).", "Intel graphics found: Intel Iris Xe Graphics.", "Models are on a fast drive (C:).", "Smart App Control is off, so Windows won't stop Bob's unsigned engines."]));
    }

    #[test]
    fn numbers_read_as_node_writes_them() {
        assert_eq!(to_fixed1(0.25), "0.3");
        assert_eq!(to_fixed1(1.04), "1.0");
        assert_eq!(gb(12.6), "13 GB");
        assert_eq!(rated_speed("UD5-6000"), 6000.0);
        assert_eq!(rated_speed("KF432C16BB/8 2666"), 2666.0);
        assert_eq!(rated_speed(""), 0.0);
        assert_eq!(date_ms("1970-01-02"), DAY);
        assert!(date_ms("soon").is_nan());
    }

    #[test]
    fn speed_history_finds_the_engine_that_slowed_a_brain() {
        let rows = vec![
            json!({ "day": "2026-11-03", "model": "a", "engine": "b1", "n": 2, "sum": 80 }),
            json!({ "day": "2026-11-01", "model": "a", "engine": "b1", "n": 1, "sum": 41 }),
            json!({ "day": "2026-11-05", "model": "a", "engine": "b2", "n": 4, "sum": 120 }),
            json!({ "day": "2026-11-02", "model": "b", "n": 3, "sum": 30 }),
        ];
        let s = speed_series(&rows);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0]["points"][0]["day"], "2026-11-01");
        assert_eq!(s[0]["changes"], json!([{ "day": "2026-11-05", "engine": "b2" }]));
        assert_eq!(s[0]["slower"], json!({ "engine": "b2", "from": "b1", "before": 40.3, "after": 30, "day": "2026-11-05" }));
        assert_eq!(s[1]["points"][0]["engine"], "");
    }
}
