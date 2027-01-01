// Bob's settings as his Node brain holds them in memory (cfg): src/config.js loadConfig, ported.
//
// config.json is read, the folders Bob uses are worked out, and inn/bob/settings.json is laid over it the way Node does
// at start: readSaved (a file that won't read counts as empty), checkSettings (a saved value of the wrong kind goes
// back to its default), newDefaults (a changed default drops the old pick once), shareDefaults, mergeSettings (every
// saved key cleaned, then merged), the one-time moves (stock Qwen in place of Bob's own brains, Hearing you off Ollama,
// Moondust to the Mercury lamp), onlyBrainEngine, callMe, autostart and the Save folder.
//
// Reading never writes. Where Node writes a one-time fix back at start (settings.json fixed or given its new
// defaults, the moves above, Bob-Net's share defaults in config.json, a broken settings.json set aside), the same
// result is worked out in memory on every read, so the answer is what Node holds after its own start. The write
// routes change settings.json through `Settings` (saveSettings and replaceSettings), which writes those fixes too.
//
// Secrets stay out: every string under a secret field name (SECRET_FIELDS, as src/secret-box.js mapSecrets finds them,
// in config.json and settings.json alike) is left out of cfg, locked or plain. Keys in inn/bob/keys.json are never
// read here; `key_saved` only says whether one is there.
//
// Not ported, because they only report on Node's own start: formatCheck (saving.js checkFormats), a waiting restore
// (backup-apply.js, which writes), saveNotes and boxNotes. Not cleaned yet (passed on as saved): moreTools
// and rentals, whose cleaners parse web addresses; nothing in GET /api/settings reads them.
//
// Everything about the computer itself (its system, user name, home folder, memory, time zone, environment keys) comes
// from a `Machine`, so tests pass a made-up one.

use crate::js::{self, at, get, is_obj, is_true, not_false, num, number, ps, string, trim, truthy};
use crate::Home;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The fixed tables read from Bob's code (crates/brain/tools/bob-tables.mjs).
pub fn tables() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../data/bob-tables.json")).expect("bob-tables.json is valid"))
}
/// Bob's shipped brain list (app/catalog.json).
pub fn catalog() -> &'static Value {
    static C: OnceLock<Value> = OnceLock::new();
    C.get_or_init(|| {
        let mut v: Value = serde_json::from_str(include_str!("../data/catalog.json")).expect("catalog.json is valid");
        js::normalize(&mut v);
        v
    })
}
fn str_list(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// Field names that hold a secret wherever they sit (src/secret-box.js SECRET_FIELDS).
pub const SECRET_FIELDS: &[&str] = &["passcode", "password", "token", "key", "apiKey", "secret", "botToken", "doorKey"];

/// The computer Bob runs on, as Node reads it live (process.platform, os.homedir(), os.userInfo(), os.totalmem(), the
/// time zone, process.env). Passed in, so tests never read the real one.
#[derive(Debug, Clone)]
pub struct Machine {
    /// process.platform: 'win32', 'darwin' or 'linux'.
    pub platform: String,
    /// process.arch: 'x64', 'arm64', ...
    pub arch: String,
    /// The environment keys Bob starts with.
    pub env: BTreeMap<String, String>,
    pub home_dir: PathBuf,
    /// os.userInfo().username.
    pub user_name: String,
    /// os.totalmem(), None when it couldn't be read.
    pub total_mem: Option<u64>,
    /// The zone Bob's clock uses when config.json names none (local-zone.js pickZone).
    pub time_zone: String,
    /// The folder of Bob's own program files (Node's appDir), which stays read-only to him.
    pub app_dir: PathBuf,
    /// os.cpus()[0].model: the processor's name as the system gives it ('' when unknown).
    pub cpu_model: String,
    /// platform.js gpuInfo: the graphics card or built-in graphics, read once at start (host.rs), or None.
    pub gpu: Option<Value>,
    /// fs.statfsSync: the bytes free on the disk that holds a folder, or None.
    pub disk_free: fn(&Path) -> Option<u64>,
    /// Programs installed outside Bob's home in fixed places (LibreOffice under /usr/lib, /opt, /Applications, Program
    /// Files): does this file exist there, and its text. Tests pass a recorded computer's answers.
    pub outside_exists: fn(&Path) -> bool,
    pub outside_read: fn(&Path) -> Option<String>,
    /// platform.js freeMemNow: the memory free right now, or None where it can't be read here (the agent's "Right now"
    /// line needs it).
    pub free_mem: fn() -> Option<u64>,
    /// The computer's own clock: minutes ahead of UTC at a moment (milliseconds since 1970), as Node's Date reads local
    /// time (getDate, getHours, new Date(y, m, d)). Tests pass a fixed one.
    pub local_offset: fn(i64) -> i64,
    /// A job that runs with nobody watching (coding_jobs.rs): the one folder its tools and commands may touch, and the
    /// sandbox every command runs in. None everywhere else.
    pub job_box: Option<std::sync::Arc<crate::job_box::JobBox>>,
}

impl Machine {
    /// A path as this computer's Node writes it: with / unless the computer is Windows. The same as the path itself on
    /// the computer it runs on; on a recorded Linux computer read on Windows, Path's \ becomes /.
    pub fn path_text(&self, p: &Path) -> String {
        let t = p.to_string_lossy().into_owned();
        if self.platform == "win32" || !cfg!(windows) {
            t
        } else {
            t.replace('\\', "/")
        }
    }

    /// This computer, read now. Only for the running program; tests build one by hand.
    pub fn this_computer() -> Machine {
        let env: BTreeMap<String, String> = std::env::vars().collect();
        let platform = match std::env::consts::OS {
            "windows" => "win32",
            "macos" => "darwin",
            other => other,
        }
        .to_string();
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            "x86" => "ia32",
            other => other,
        }
        .to_string();
        let home_dir = env.get(if platform == "win32" { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
        let user_name = env.get("USER").or_else(|| env.get("USERNAME")).cloned().filter(|s| !s.is_empty()).unwrap_or_else(passwd_name);
        let total_mem = mem_total();
        let cpu_model = crate::host::cpu_model(&platform);
        let gpu = crate::host::gpu_info(&platform, &arch, total_mem.unwrap_or(0) as f64, &cpu_model, env.get("BOB_PLATFORM").map(String::as_str));
        Machine {
            total_mem,
            cpu_model,
            gpu,
            disk_free: crate::host::disk_free,
            outside_exists: |p| p.exists(),
            outside_read: |p| std::fs::read_to_string(p).ok(),
            free_mem: mem_available,
            local_offset,
            job_box: None,
            time_zone: local_zone(&env),
            app_dir: std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default(),
            platform,
            arch,
            env,
            home_dir,
            user_name,
        }
    }

    /// A made-up Linux computer for tests.
    pub fn test() -> Machine {
        Machine {
            platform: "linux".into(),
            arch: "x64".into(),
            // Under a test, as Node's BOB_TEST: nothing reaches the computer's real Recycle Bin or Trash (recycle.rs).
            env: BTreeMap::from([("BOB_TEST".to_string(), "1".to_string())]),
            home_dir: PathBuf::from("/nonexistent-home"),
            user_name: "tester".into(),
            total_mem: Some(32 << 30),
            time_zone: "UTC".into(),
            app_dir: PathBuf::from("/nonexistent-app"),
            cpu_model: "Test CPU".into(),
            gpu: None,
            disk_free: |_| None,
            outside_exists: |_| false,
            outside_read: |_| None,
            free_mem: || Some(20 << 30),
            local_offset: |_| 0,
            job_box: None,
        }
    }

    pub fn env(&self, k: &str) -> Option<&str> {
        self.env.get(k).map(String::as_str)
    }
    /// platform.js OS: 'win', 'mac' or 'linux' (BOB_PLATFORM wins, for tests).
    pub fn os(&self) -> &'static str {
        let p = self.env("BOB_PLATFORM").filter(|s| !s.is_empty()).unwrap_or(&self.platform);
        match p {
            "win32" | "win" => "win",
            "darwin" | "mac" => "mac",
            _ => "linux",
        }
    }
    /// platform.js exeName.
    pub fn exe_name(&self, base: &str) -> String {
        let b = strip_exe(base);
        if self.os() == "win" {
            format!("{b}.exe")
        } else {
            b.to_string()
        }
    }
    /// platform.js onPath: a program on the PATH, or None.
    pub fn on_path(&self, name: &str) -> Option<PathBuf> {
        let path = self.env("PATH").or_else(|| self.env("Path")).unwrap_or("");
        let sep = if self.platform == "win32" { ';' } else { ':' };
        path.split(sep).filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| p.is_file() && executable(p))
    }
}

fn strip_exe(s: &str) -> &str {
    if s.len() >= 4 && s[s.len() - 4..].eq_ignore_ascii_case(".exe") {
        &s[..s.len() - 4]
    } else {
        s
    }
}

#[cfg(unix)]
fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
fn executable(_: &Path) -> bool {
    true
}

fn passwd_name() -> String {
    let uid = std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).and_then(|l| l.split_whitespace().nth(1).map(String::from)));
    let (Some(uid), Ok(pw)) = (uid, std::fs::read_to_string("/etc/passwd")) else { return String::new() };
    pw.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.len() > 2 && f[2] == uid).then(|| f[0].to_string())
    })
    .unwrap_or_default()
}

/// platform.js freeMemNow: BOB_FREE_MEM_GB when set (Bob's tests set it so the computer running them doesn't decide),
/// else what os.freemem() reads (Linux MemAvailable, Windows GlobalMemoryStatusEx's available memory), and on a Mac
/// vm_stat's free + inactive + speculative + purgeable pages, as Bob reads it there (os.freemem() alone counts only
/// the free pages, far too low on a Mac).
/// Free memory now in bytes (mem_available), for the conductor's memory ladder.
pub fn free_ram_now() -> Option<u64> {
    mem_available()
}

/// The computer's RAM in bytes, for the memory ladder's thresholds.
pub fn total_ram_now() -> Option<u64> {
    mem_total()
}

fn mem_available() -> Option<u64> {
    if let Some(gb) = std::env::var("BOB_FREE_MEM_GB").ok().and_then(|v| v.trim().parse::<f64>().ok()) {
        return Some((gb * 1024f64.powi(3)) as u64);
    }
    free_now()
}

#[cfg(target_os = "linux")]
fn free_now() -> Option<u64> {
    meminfo("MemAvailable:")
}

#[cfg(target_os = "linux")]
fn mem_total() -> Option<u64> {
    meminfo("MemTotal:")
}

#[cfg(target_os = "linux")]
fn meminfo(key: &str) -> Option<u64> {
    let t = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = t.lines().find(|l| l.starts_with(key))?.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

#[cfg(windows)]
fn memory_status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: MEMORYSTATUSEX is plain data; dwLength is set as the call requires before it fills the rest.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m)
}

#[cfg(windows)]
fn free_now() -> Option<u64> {
    memory_status().map(|m| m.ullAvailPhys)
}

#[cfg(windows)]
fn mem_total() -> Option<u64> {
    memory_status().map(|m| m.ullTotalPhys)
}

#[cfg(target_os = "macos")]
fn sysctl_u64(name: &str) -> Option<u64> {
    let c = std::ffi::CString::new(name).ok()?;
    let mut v = 0u64;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: the name is a valid C string and the output buffer is a u64 whose size is passed in len.
    let r = unsafe { libc::sysctlbyname(c.as_ptr(), &mut v as *mut u64 as *mut libc::c_void, &mut len, std::ptr::null_mut(), 0) };
    (r == 0 && len > 0).then_some(v)
}

#[cfg(target_os = "macos")]
fn mem_total() -> Option<u64> {
    sysctl_u64("hw.memsize")
}

#[cfg(target_os = "macos")]
fn free_now() -> Option<u64> {
    let out = std::process::Command::new("/usr/bin/vm_stat").output().ok();
    let bytes = out.map(|o| vm_stat_free(&String::from_utf8_lossy(&o.stdout))).unwrap_or(0);
    if bytes > 0 {
        return Some(mem_total().map_or(bytes, |t| bytes.min(t)));
    }
    // os.freemem() on a Mac: the free pages only.
    let pages = sysctl_u64("vm.page_free_count")?;
    // SAFETY: sysconf takes no pointers.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * page.max(0) as u64)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn free_now() -> Option<u64> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn mem_total() -> Option<u64> {
    None
}

/// platform.js parseVmStat: free + inactive + speculative + purgeable pages, times the page size it names (16 KB if
/// it names none).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn vm_stat_free(text: &str) -> u64 {
    let page = text.split("page size of ").nth(1).and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse::<u64>().ok()).filter(|&n| n > 0).unwrap_or(16384);
    let n = |k: &str| -> u64 {
        let key = format!("Pages {k}:");
        text.split(key.as_str()).nth(1).and_then(|r| r.split_whitespace().next()).and_then(|v| v.trim_end_matches('.').parse().ok()).unwrap_or(0)
    };
    (n("free") + n("inactive") + n("speculative") + n("purgeable")) * page
}

/// Minutes ahead of UTC on this computer's clock at `ms`: localtime_r's tm_gmtoff on Mac and Linux, and on Windows the
/// UTC time turned into local time by the system's own zone rules (SystemTimeToTzSpecificLocalTime). 0 when it can't
/// be read. The Windows reader is unproven in our lab, as we have yet to test it on that system.
#[cfg(unix)]
fn local_offset(ms: i64) -> i64 {
    let t = ms.div_euclid(1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r writes only into tm, which lives here.
    let ok = !unsafe { libc::localtime_r(&t, &mut tm) }.is_null();
    if ok {
        tm.tm_gmtoff as i64 / 60
    } else {
        0
    }
}
#[cfg(windows)]
fn local_offset(ms: i64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    // FILETIME counts 100 ns steps from 1601.
    let ticks = (ms + 11_644_473_600_000) * 10_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut here: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut back = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: each call reads and writes only the structs above.
    let ok = unsafe { FileTimeToSystemTime(&ft, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here) != 0 && SystemTimeToFileTime(&here, &mut back) != 0 };
    if !ok {
        return 0;
    }
    let local = ((back.dwHighDateTime as i64) << 32 | back.dwLowDateTime as i64) / 10_000 - 11_644_473_600_000;
    (local - ms.div_euclid(1000) * 1000).div_euclid(60_000)
}
#[cfg(not(any(unix, windows)))]
fn local_offset(_ms: i64) -> i64 {
    0
}

fn local_zone(env: &BTreeMap<String, String>) -> String {
    if let Some(tz) = env.get("TZ").map(|s| s.trim_start_matches(':')).filter(|s| !s.is_empty()) {
        return tz.to_string();
    }
    if let Ok(t) = std::fs::read_to_string("/etc/timezone") {
        let t = t.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Ok(l) = std::fs::read_link("/etc/localtime") {
        let s = l.to_string_lossy();
        if let Some(i) = s.find("zoneinfo/") {
            return s[i + 9..].to_string();
        }
    }
    "UTC".into()
}

// ---------------------------------------------------------------- small helpers

fn obj(v: &mut Value) -> &mut Map<String, Value> {
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().unwrap()
}
/// `cfg.k = cfg.k || {}` and the object.
fn ensure<'a>(cfg: &'a mut Map<String, Value>, k: &str) -> &'a mut Map<String, Value> {
    if !truthy(cfg.get(k)) || !cfg[k].is_object() {
        cfg.insert(k.into(), Value::Object(Map::new()));
    }
    cfg.get_mut(k).and_then(Value::as_object_mut).unwrap()
}
fn sv(s: impl Into<String>) -> Value {
    Value::String(s.into())
}
fn pv(p: &Path) -> Value {
    sv(ps(p))
}

/// `[...new Set(list)]` on values (strings compare by value).
fn unique(list: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for v in list {
        let dup = matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null) && out.contains(&v);
        if !dup {
            out.push(v);
        }
    }
    out
}

/// A value that JavaScript holds as undefined: deepMerge writes it over what was there, so the key is gone after.
pub const UNDEF: &str = "\u{0}undefined\u{0}";
pub(crate) fn undef() -> Value {
    sv(UNDEF)
}
pub(crate) fn is_undef(v: &Value) -> bool {
    v.as_str() == Some(UNDEF)
}
/// Takes every undefined out of a tree.
pub(crate) fn strip_undef(v: &mut Value) {
    match v {
        Value::Object(o) => {
            let gone: Vec<String> = o.iter().filter(|(_, x)| is_undef(x)).map(|(k, _)| k.clone()).collect();
            for k in gone {
                o.shift_remove(&k);
            }
            o.values_mut().for_each(strip_undef);
        }
        Value::Array(a) => a.iter_mut().for_each(|x| {
            if is_undef(x) {
                *x = Value::Null;
            } else {
                strip_undef(x)
            }
        }),
        _ => {}
    }
}

/// config.js deepMerge.
pub fn deep_merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        if is_undef(v) {
            into.shift_remove(k);
            continue;
        }
        let both = v.is_object() && truthy(into.get(k)) && into.get(k).is_some_and(Value::is_object);
        if both {
            deep_merge(into.get_mut(k).and_then(Value::as_object_mut).unwrap(), v.as_object().unwrap());
        } else {
            into.insert(k.clone(), v.clone());
        }
    }
}

// ---------------------------------------------------------------- finding programs

fn within(dir: &Path, p: &Path) -> bool {
    let p = if p.is_absolute() { js::resolve(p) } else { js::resolve(&std::env::current_dir().unwrap_or_default().join(p)) };
    let d = js::resolve(dir);
    p.strip_prefix(&d).is_ok()
}

/// config.js pickLlamaExe.
pub fn pick_llama_exe(m: &Machine, configured: Option<&Value>, agent_dir: &Path, brain_engine: Option<&Value>) -> Value {
    let everyday = agent_dir.join("llama.cpp");
    let be = agent_dir.join("brain-engine");
    let conf = configured.filter(|v| truthy(Some(v))).cloned();
    let conf_path = conf.as_ref().and_then(Value::as_str).map(PathBuf::from);
    let here = conf_path.as_ref().is_some_and(|p| p.exists());
    if let Some(p) = conf_path.as_ref().filter(|p| here && !within(&everyday, p) && !within(&be, p)) {
        return pv(p);
    }
    let name = if m.platform == "win32" { "llama-server.exe" } else { "llama-server" };
    let look = |dir: &Path, subs: &[&str]| subs.iter().map(|s| if s.is_empty() { dir.join(name) } else { dir.join(s).join(name) }).find(|p| p.exists());
    if !matches!(brain_engine, Some(Value::Bool(false))) {
        if let Some(p) = look(&be, &["", "bin"]) {
            return pv(&p);
        }
    }
    if let Some(p) = conf_path.as_ref().filter(|p| here && within(&everyday, p)) {
        return pv(p);
    }
    if let Some(p) = look(&everyday, &["", "bin", "Release", "build/bin"]) {
        return pv(&p);
    }
    if m.platform == "linux" {
        if let Some(q) = m.on_path(name) {
            return pv(&q);
        }
    }
    match (&conf, &conf_path) {
        (Some(c), Some(p)) if !within(&be, p) => c.clone(),
        _ => pv(&everyday.join(name)),
    }
}

/// config.js findExe.
pub fn find_exe(m: &Machine, configured: Option<&Value>, dir: &Path, names: &[String]) -> Value {
    if let Some(p) = configured.and_then(Value::as_str).filter(|s| !s.is_empty() && Path::new(s).exists()) {
        return sv(p);
    }
    let mut names: Vec<String> = names.to_vec();
    if m.platform != "win32" {
        let mut seen = Vec::new();
        for n in names.iter().map(|n| strip_exe(n).to_string()) {
            if !seen.contains(&n) {
                seen.push(n);
            }
        }
        names = seen;
    }
    for sub in ["", "bin", "Release", "build/bin"] {
        for n in &names {
            let p = if sub.is_empty() { dir.join(n) } else { dir.join(sub).join(n) };
            if p.exists() {
                return pv(&p);
            }
        }
    }
    if m.platform == "linux" {
        for n in &names {
            if let Some(p) = m.on_path(n) {
                return pv(&p);
            }
        }
    }
    if truthy(configured) {
        return configured.unwrap().clone();
    }
    pv(&dir.join(&names[0]))
}

/// config.js ollamaModelsDir.
fn ollama_models_dir(m: &Machine, agent_dir: &Path) -> PathBuf {
    if let Some(d) = m.env("OLLAMA_MODELS").filter(|s| !s.is_empty()) {
        return PathBuf::from(d);
    }
    let own = agent_dir.join("models");
    if own.join("manifests").exists() {
        return own;
    }
    let usual = m.home_dir.join(".ollama").join("models");
    if usual.exists() {
        usual
    } else {
        own
    }
}

/// config.js pinokioRoots.
fn pinokio_roots(m: &Machine) -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = if m.platform == "win32" { "CDEFG".chars().map(|d| PathBuf::from(format!("{d}:\\pinokio"))).collect() } else { vec![] };
    homes.push(m.home_dir.join("pinokio"));
    homes.into_iter().filter(|h| h.exists()).flat_map(|h| [h.join("api"), h.join("drive")]).collect()
}

// ---------------------------------------------------------------- loadConfig

/// What loadConfig leaves in memory, worked out fresh (nothing is written).
pub fn load(home: &Home, m: &Machine) -> Value {
    let mut cfg = load_full(home, m).0;
    // The person who is in (Switch user): their chats, memory and e-mail account in place of the owner's.
    crate::people::overlay(&mut cfg);
    // Lock my chats and memory: a chat or the memory file first saved while the lock is on is saved locked.
    crate::vault::note(&cfg);
    cfg
}

/// The owner's own settings, whoever is signed in (the passcode reset goes to the owner's account).
pub fn load_owner(home: &Home, m: &Machine) -> Value {
    load_full(home, m).0
}

/// loadConfig, and settings.json as Node leaves it on disk once it has started (fixed, given its new defaults and the
/// one-time moves). Node writes those fixes at start; Lightsmith works them out again from the file on every call,
/// which gives the same result since each fix is done once (a second pass changes nothing).
fn load_full(home: &Home, m: &Machine) -> (Value, Map<String, Value>) {
    let mut root = js::read_json(&home.config_file).unwrap_or_else(|| json!({}));
    let cfg = obj(&mut root);
    cfg.insert("configFile".into(), pv(&home.config_file));
    let agent = home.agent_dir.clone();
    cfg.insert("agentDir".into(), pv(&agent));
    if let Some(u) = m.env("BOB_OLLAMA_URL").filter(|s| !s.is_empty()) {
        cfg.insert("ollamaUrl".into(), sv(u));
    }
    if let Some(p) = m.env("BOB_PORT").filter(|s| !s.is_empty()) {
        cfg.insert("port".into(), num(js::str_number(p)));
    }
    if !cfg.get("readRoots").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        let roots: Vec<Value> = ["Documents", "Desktop", "Downloads"].iter().map(|d| m.home_dir.join(d)).filter(|d| d.exists()).map(|d| pv(&d)).collect();
        cfg.insert("readRoots".into(), Value::Array(roots));
    }
    ensure(cfg, "models");
    if !truthy(cfg.get("painter")) {
        cfg.insert("painter".into(), json!({ "engine": "comfy" }));
    }
    {
        let painter = ensure(cfg, "painter");
        let sd = ensure(painter, "sdcpp");
        let exe = find_exe(m, sd.get("exe"), &agent.join("sd.cpp"), &[m.exe_name("sd-cli"), m.exe_name("sd")]);
        sd.insert("exe".into(), exe);
    }
    {
        let lc = ensure(cfg, "llamacpp");
        let exe = pick_llama_exe(m, lc.get("exe"), &agent, lc.get("brainEngine"));
        lc.insert("exe".into(), exe);
    }
    if at(&Value::Object(cfg.clone()), &["stt", "provider"]).and_then(Value::as_str) == Some("whispercpp") {
        let stt = cfg.get_mut("stt").and_then(Value::as_object_mut).unwrap();
        let exe = find_exe(m, stt.get("exe"), &agent.join("whisper.cpp"), &[m.exe_name("whisper-cli")]);
        stt.insert("exe".into(), exe);
    }
    {
        let tts = ensure(cfg, "tts");
        let exe = find_exe(m, tts.get("exe"), &agent.join("piper"), &[m.exe_name("piper")]);
        tts.insert("exe".into(), exe);
    }
    let inn = home.inn_dir.clone();
    let data = home.data_dir.clone();
    cfg.insert("innDir".into(), pv(&inn));
    cfg.insert("dataDir".into(), pv(&data));
    cfg.insert("ledgerDir".into(), pv(&inn.join("ledger")));
    cfg.insert("painterDir".into(), pv(&inn.join("painter")));
    cfg.insert("defaultPainterDir".into(), pv(&inn.join("painter")));
    cfg.insert("archiveDir".into(), pv(&inn.join("archive")));
    cfg.insert("noticeBoard".into(), pv(&inn.join("notice-board.md")));
    cfg.insert("logbook".into(), pv(&inn.join("logbook.md")));
    cfg.insert("memoryFile".into(), pv(&inn.join("bob-memory.md")));
    let mut rr = vec![pv(&inn)];
    rr.extend(js::concat_list(cfg.get("readRoots")));
    cfg.insert("readRoots".into(), Value::Array(unique(rr)));
    let own_ro = vec![pv(&m.app_dir), pv(&agent.join("backup")), pv(&data)];
    cfg.insert("ownReadOnlyRoots".into(), Value::Array(own_ro.clone()));
    let mut ro = js::concat_list(cfg.get("readOnlyRoots"));
    ro.extend(own_ro);
    cfg.insert("readOnlyRoots".into(), Value::Array(unique(ro)));
    // The name Bob falls back to: the one in config.json, else the computer's user name.
    let windows_name = if truthy(cfg.get("userName")) {
        cfg["userName"].clone()
    } else {
        let u = if m.user_name.is_empty() { "friend".to_string() } else { m.user_name.clone() };
        let mut c = u.chars();
        sv(c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default())
    };
    cfg.insert("windowsName".into(), windows_name.clone());
    cfg.insert("userName".into(), windows_name);
    // Not enumerable in Node; kept here so the settings view can say whether config.json names the zone.
    let zone_set = truthy(cfg.get("timeZone"));
    cfg.insert("timeZoneSet".into(), Value::Bool(zone_set));
    if !zone_set {
        cfg.insert("timeZone".into(), sv(m.time_zone.clone()));
    }
    {
        let comfy = ensure(cfg, "comfy");
        if let Some(w) = comfy.get("workflowFile").and_then(Value::as_str).filter(|w| !w.is_empty() && !js::is_abs(w)) {
            let p = js::resolve(&m.app_dir.join(w));
            comfy.insert("workflowFile".into(), pv(&p));
        }
    }
    // The card's size as found at start, for everything that places a model, when none is set by hand (Bob's server.js
    // does the same after its hardware scan).
    if !truthy(cfg.get("gpuVramGB")) {
        if let Some(gb) = m.gpu.as_ref().filter(|g| !truthy(g.get("integrated"))).and_then(|g| g.get("vramGB")).filter(|v| truthy(Some(v))) {
            cfg.insert("cardGB".into(), gb.clone());
        }
    }
    if !truthy(cfg.get("bobModelsDir")) {
        cfg.insert("bobModelsDir".into(), pv(&agent.join("models").join("bob")));
    }
    {
        let lc = ensure(cfg, "llamacpp");
        if !truthy(lc.get("ollamaModelsDir")) {
            lc.insert("ollamaModelsDir".into(), pv(&ollama_models_dir(m, &agent)));
        }
    }
    if !truthy(cfg.get("modelSearchRoots")) {
        let mut roots = vec![pv(&agent.join("models")), cfg["llamacpp"]["ollamaModelsDir"].clone()];
        roots.extend(pinokio_roots(m).iter().map(|p| pv(p)));
        cfg.insert("modelSearchRoots".into(), Value::Array(roots));
    }
    // 1.5.32: a context above 32K in config.json is from before 1.5.19 and is set aside.
    {
        let lc = ensure(cfg, "llamacpp");
        if number(lc.get("ctx")) > 32768.0 {
            let old = lc.shift_remove("ctx").unwrap_or(Value::Null);
            lc.insert("legacyCtx".into(), old);
        }
    }
    cfg.insert("settingsFile".into(), pv(&home.settings_file()));
    let hand_engine = cfg.get("engine").cloned();
    let hand_brain_engine = at(&Value::Object(cfg.clone()), &["llamacpp", "brainEngine"]).cloned();

    // Items 233 and 234: settings.json, checked against what config.json says, given its new defaults, merged.
    let saved = match js::read_json(&home.settings_file()) {
        Some(v @ Value::Object(_)) => v,
        _ => json!({}),
    };
    let (mut kept, fixed) = check_settings(&Value::Object(cfg.clone()), &saved, "");
    let odd_seen = kept.get("defaultsSeen").is_some_and(|v| !v.is_array());
    let fixed_any = !fixed.is_empty();
    cfg.insert("settingsFixed".into(), Value::Array(fixed.into_iter().map(Value::String).collect()));
    let applied = new_defaults(&mut kept);
    // Node writes `kept` back only when something was fixed or a new default was applied.
    let mut disk = if fixed_any || odd_seen || !applied.is_empty() { kept.clone() } else { saved.as_object().cloned().unwrap_or_default() };
    share_defaults(cfg, &applied);
    merge_settings(cfg, &kept, m);
    // 1.5.245: stock Qwen in place of Bob's own brains, once, where Qwen's file is here.
    if applied.iter().any(|a| a == "stock-qwen-brains") {
        let (models, moved) = move_bob_brains(cfg);
        if moved {
            save_settings(cfg, &mut disk, &json!({ "models": models }), m);
        }
    }
    // Nov 16 2026: Hearing you moves off Ollama once.
    if applied.iter().any(|a| a == "native-hearing") {
        let gemma = catalog_file_for(cfg, "gemma4-e4b").is_some_and(|f| f.get("gguf").is_some() && f.get("mmproj").is_some());
        if let Some(stt) = native_hearing(cfg, gemma) {
            save_settings(cfg, &mut disk, &json!({ "stt": stt }), m);
        }
    }
    // Nov 14 2026: Moondust becomes the Mercury lamp once.
    if let Some(moved) = lamp_move(cfg.get("style")) {
        cfg.insert("style".into(), moved.clone());
        save_settings(cfg, &mut disk, &json!({ "style": moved }), m);
    }
    let moved = only_brain_engine(cfg, m, hand_engine.as_ref(), hand_brain_engine.as_ref());
    if !moved.is_empty() {
        let lc = ensure(cfg, "llamacpp");
        let exe = pick_llama_exe(m, lc.get("exe"), &agent, lc.get("brainEngine"));
        lc.insert("exe".into(), exe);
    }
    cfg.insert("engineMoved".into(), json!(moved));
    if truthy(cfg.get("callMe")) {
        let c = cfg["callMe"].clone();
        cfg.insert("userName".into(), c);
    }
    let auto = is_true(cfg.get("autostart"));
    cfg.insert("autostart".into(), Value::Bool(auto));
    apply_save_dir(cfg);
    strip_undef(&mut root);
    drop_secrets(&mut root, 0);
    let mut d = Value::Object(disk);
    strip_undef(&mut d);
    (root, d.as_object().cloned().unwrap_or_default())
}

/// Every secret field's string left out (secret-box.js mapSecrets walks ten levels deep).
fn drop_secrets(v: &mut Value, depth: usize) {
    if depth > 10 {
        return;
    }
    if let Value::Object(o) = v {
        let gone: Vec<String> = o.iter().filter(|(k, x)| SECRET_FIELDS.contains(&k.as_str()) && x.as_str().is_some_and(|s| !s.is_empty())).map(|(k, _)| k.clone()).collect();
        for k in gone {
            o.shift_remove(&k);
        }
        for x in o.values_mut() {
            if x.is_object() || x.is_array() {
                drop_secrets(x, depth + 1);
            }
        }
    } else if let Value::Array(a) = v {
        for x in a {
            drop_secrets(x, depth + 1);
        }
    }
}

/// config.js saveSettings during the start: the cleaned change merged into cfg and into the file as it would be saved.
fn save_settings(cfg: &mut Map<String, Value>, disk: &mut Map<String, Value>, patch: &Value, m: &Machine) {
    let safe = clean(patch, m);
    deep_merge(disk, &safe);
    deep_merge(cfg, &safe);
}

/// Bob's settings for a change (the write routes): cfg as Node holds it in memory, and inn/bob/settings.json as saved.
/// `save` and `replace` are config.js saveSettings and replaceSettings: the change is cleaned (clean), written into
/// the file whole (two spaces, as writeJsonAtomic(file, saved, 2)) and laid over cfg the same way. cfg keeps the
/// secrets out (load), so a change never brings one into an answer.
pub struct Settings {
    pub cfg: Value,
    /// settings-undo.js quietOnce: Put it back's own change isn't recorded.
    pub quiet: bool,
    file: PathBuf,
    disk: Map<String, Value>,
    m: Machine,
}

impl Settings {
    pub fn open(home: &Home, m: &Machine) -> Settings {
        let (cfg, disk) = load_full(home, m);
        Settings { cfg, quiet: false, file: home.settings_file(), disk, m: m.clone() }
    }

    fn cfg_mut(&mut self) -> &mut Map<String, Value> {
        if !self.cfg.is_object() {
            self.cfg = json!({});
        }
        self.cfg.as_object_mut().unwrap()
    }

    fn write(&self) -> std::io::Result<()> {
        let mut v = Value::Object(self.disk.clone());
        strip_undef(&mut v);
        crate::saving::save_json(&self.file, &v, 2)
    }

    /// The keys a change touches, as cfg holds them now (settings-undo.js listens with them: config.js snap).
    fn snap(&self, safe: &Map<String, Value>) -> crate::settings_undo::Snap {
        safe.keys().map(|k| (k.clone(), self.cfg.get(k).filter(|v| !is_undef(v)).cloned())).collect()
    }

    /// config.js tellWatcher: Settings undo (last 20) records the change while its switch is on.
    fn tell_undo(&self, before: crate::settings_undo::Snap, safe: &Map<String, Value>) {
        if self.quiet {
            return;
        }
        let after = self.snap(safe);
        crate::settings_undo::record(&self.cfg, &before, &after, js::now_ms());
    }

    /// config.js saveSettings: merged key by key (deepMerge).
    pub fn save(&mut self, patch: &Value) -> std::io::Result<()> {
        let safe = clean(patch, &self.m);
        let before = self.snap(&safe);
        deep_merge(&mut self.disk, &safe);
        self.write()?;
        deep_merge(self.cfg_mut(), &safe);
        strip_undef(&mut self.cfg);
        self.tell_undo(before, &safe);
        Ok(())
    }

    /// config.js replaceSettings: each key saved whole, so an emptied box really clears; then applyProjects.
    pub fn replace(&mut self, patch: &Value) -> std::io::Result<()> {
        let safe = clean(patch, &self.m);
        let before = self.snap(&safe);
        for (k, v) in &safe {
            if is_undef(v) {
                self.disk.shift_remove(k);
            } else {
                self.disk.insert(k.clone(), v.clone());
            }
        }
        self.write()?;
        let m = self.m.clone();
        let cfg = self.cfg_mut();
        for (k, v) in safe.clone() {
            if is_undef(&v) {
                cfg.shift_remove(&k);
            } else {
                cfg.insert(k, v);
            }
        }
        apply_projects(cfg, &m);
        strip_undef(&mut self.cfg);
        self.tell_undo(before, &safe);
        Ok(())
    }

    /// settings.json as it stands after the changes so far.
    pub fn saved(&self) -> &Map<String, Value> {
        &self.disk
    }
}

/// Whether a key is saved in inn/bob/keys.json (or set in the environment), as secret-box.js keyValue finds one. The
/// key itself is never read: a locked one counts as there.
pub fn key_saved(cfg: &Value, m: &Machine, name: &str) -> bool {
    // An environment key wins when it is set at all, even to spaces (secret-box.js keyValue).
    let data = Path::new(get(cfg, "dataDir").and_then(Value::as_str).unwrap_or(""));
    if let Some(v) = crate::secret_box::env_key(data, m, name) {
        return !trim(&v).is_empty();
    }
    crate::secret_box::has_key(data, name)
}

// ---------------------------------------------------------------- item 234: kinds

fn kind_of(v: Option<&Value>) -> &'static str {
    match v {
        None | Some(Value::Null) => "",
        Some(Value::Array(_)) => "list",
        Some(Value::Number(n)) => {
            if n.as_f64().is_some_and(f64::is_finite) {
                "number"
            } else {
                "bad"
            }
        }
        Some(Value::String(_)) => "string",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Object(_)) => "object",
    }
}

/// config.js checkSettings: (kept, fixed).
pub fn check_settings(defaults: &Value, saved: &Value, at_: &str) -> (Map<String, Value>, Vec<String>) {
    let mut kept = Map::new();
    let mut fixed = Vec::new();
    if let Some(s) = saved.as_object() {
        for (k, v) in s {
            let d = get(defaults, k);
            let (want, got) = (kind_of(d), kind_of(Some(v)));
            if want.is_empty() || got.is_empty() || want == got {
                if want == "object" && got == "object" {
                    let (r, f) = check_settings(d.unwrap(), v, &format!("{at_}{k}."));
                    kept.insert(k.clone(), Value::Object(r));
                    fixed.extend(f);
                } else {
                    kept.insert(k.clone(), v.clone());
                }
                continue;
            }
            fixed.push(format!("{at_}{k}"));
        }
    }
    (kept, fixed)
}

/// config.js NEW_DEFAULTS: (id, keys dropped once).
pub const NEW_DEFAULTS: &[(&str, &[&str])] = &[("tesseract-icon", &["lookIcon"]), ("scut-400", &["share.scutMbps", "share.scutMbpsChosen"]), ("stock-qwen-brains", &[]), ("native-hearing", &[])];

/// config.js newDefaults: drops each new default's old pick once. Returns the ids applied now.
pub fn new_defaults(kept: &mut Map<String, Value>) -> Vec<String> {
    let mut seen: Vec<Value> = kept.get("defaultsSeen").and_then(Value::as_array).map(|a| a.iter().filter(|x| x.is_string()).cloned().collect()).unwrap_or_default();
    let mut applied = Vec::new();
    for (id, keys) in NEW_DEFAULTS {
        if seen.iter().any(|s| s == id) {
            continue;
        }
        for k in *keys {
            match k.split_once('.') {
                None => {
                    kept.shift_remove(*k);
                }
                Some((g, sub)) => {
                    if let Some(Value::Object(o)) = kept.get_mut(g) {
                        o.shift_remove(sub);
                    }
                }
            }
        }
        seen.push(sv(*id));
        applied.push(id.to_string());
    }
    kept.insert("defaultsSeen".into(), Value::Array(seen));
    applied
}

/// config.js shareDefaults: Bob-Net's own new defaults, in config.json's share.
fn share_defaults(cfg: &mut Map<String, Value>, applied: &[String]) {
    let keys: Vec<&str> = NEW_DEFAULTS.iter().filter(|(id, _)| applied.iter().any(|a| a == id)).flat_map(|(_, k)| k.iter()).filter_map(|k| k.strip_prefix("share.")).collect();
    if let Some(Value::Object(share)) = cfg.get_mut("share") {
        if keys.iter().any(|k| share.contains_key(*k)) {
            for k in keys {
                share.shift_remove(k);
            }
        }
    }
}

/// config.js mergeSettings: deepMerge(cfg, clean(patch)), then applyProjects.
pub fn merge_settings(cfg: &mut Map<String, Value>, patch: &Map<String, Value>, m: &Machine) {
    // clean() throws on rented brains cleanRentals can't read (a null rental, null limits); loadConfig catches it and
    // applies none of settings.json ("settings.json couldn't be applied ...; using the defaults").
    if patch.get("rentals").is_some_and(|r| truthy(Some(r)) && crate::rent::clean_throws(r)) {
        return;
    }
    let safe = clean(&Value::Object(patch.clone()), m);
    deep_merge(cfg, &safe);
    apply_projects(cfg, m);
}

fn apply_projects(cfg: &mut Map<String, Value>, m: &Machine) {
    if let Some(Value::Array(list)) = cfg.get("projectList") {
        let mut p = Map::new();
        for x in list {
            if let (Some(n), Some(path)) = (get(x, "name"), get(x, "path")) {
                p.insert(string(Some(n)), path.clone());
            }
        }
        cfg.insert("projects".into(), Value::Object(p));
    }
    if truthy(cfg.get("defaultProject")) {
        let dp = string(cfg.get("defaultProject"));
        let ok = cfg.get("projects").and_then(|p| p.get(&dp)).is_some_and(|v| truthy(Some(v)));
        if !ok {
            cfg.insert("defaultProject".into(), sv(""));
        }
    }
    apply_notes(cfg, m);
    apply_code_copy(cfg);
}

/// notes-folders.js applyNotes.
fn apply_notes(cfg: &mut Map<String, Value>, m: &Machine) {
    let Some(Value::Array(read_roots)) = cfg.get("readRoots").cloned() else { return };
    let before: Vec<Value> = js::concat_list(cfg.get("notesReadRoots"));
    let key = |p: &str| {
        let r = ps(&js::resolve(Path::new(p)));
        if m.platform == "linux" {
            r
        } else {
            r.to_lowercase()
        }
    };
    let sep = std::path::MAIN_SEPARATOR;
    let own_roots: Vec<String> = js::concat_list(cfg.get("ownReadOnlyRoots")).iter().map(|r| string(Some(r))).collect();
    let own = |p: &str| {
        own_roots.iter().any(|r| {
            let (a, b) = (key(p), key(r));
            a == b || a.starts_with(&if b.ends_with(sep) { b.clone() } else { format!("{b}{sep}") })
        })
    };
    let add: Vec<String> = if is_true(cfg.get("docTools")) {
        clean_notes_folders(cfg.get("notesFolders")).iter().filter_map(|n| n.get("path").and_then(Value::as_str).map(String::from)).filter(|p| Path::new(p).is_dir() && !own(p)).collect()
    } else {
        vec![]
    };
    let base: Vec<Value> = read_roots.into_iter().filter(|r| !before.contains(r)).collect();
    let notes: Vec<Value> = add.iter().filter(|p| !base.iter().any(|b| key(&string(Some(b))) == key(p))).map(|p| sv(p.as_str())).collect();
    let mut all = base;
    all.extend(notes.iter().cloned());
    cfg.insert("notesReadRoots".into(), Value::Array(notes));
    cfg.insert("readRoots".into(), Value::Array(all));
}

/// self-work.js applyCodeCopy: code copies are projects while "Work on repositories" is on.
pub(crate) fn apply_code_copy(cfg: &mut Map<String, Value>) {
    let mut projects = js::spread(cfg.get("projects"));
    let inn = cfg.get("innDir").and_then(Value::as_str).unwrap_or("").to_string();
    if !inn.is_empty() {
        let root = Path::new(&inn).join("own-code");
        let gone: Vec<String> = projects.iter().filter(|(_, v)| v.as_str().is_some_and(|p| within(&root, Path::new(p)))).map(|(k, _)| k.clone()).collect();
        for k in gone {
            projects.shift_remove(&k);
        }
        if at(&Value::Object(cfg.clone()), &["selfWork", "enabled"]) == Some(&Value::Bool(true)) {
            for (id, name) in repos_of(cfg) {
                let dir = root.join(&id);
                if dir.join(".git").exists() {
                    projects.insert(format!("{name} (code copy)"), pv(&dir));
                }
            }
        }
    }
    cfg.insert("projects".into(), Value::Object(projects));
}

/// self-work.js reposOf: (id, name), Bob's own first.
pub fn repos_of(cfg: &Map<String, Value>) -> Vec<(String, String)> {
    let mut out = vec![("bob".to_string(), "Bob".to_string())];
    out.extend(clean_repos(at(&Value::Object(cfg.clone()), &["selfWork", "repos"])).into_iter().map(|r| (r["id"].as_str().unwrap_or("").to_string(), r["name"].as_str().unwrap_or("").to_string())));
    out
}

/// config.js applySaveDir.
pub fn apply_save_dir(cfg: &mut Map<String, Value>) {
    let own = if truthy(cfg.get("defaultPainterDir")) { cfg["defaultPainterDir"].clone() } else { cfg.get("painterDir").cloned().unwrap_or(Value::Null) };
    cfg.insert("defaultPainterDir".into(), own.clone());
    let want = clean_dir(cfg.get("saveDir"));
    let ok = !want.is_empty() && Path::new(&want).is_dir();
    cfg.insert("painterDir".into(), if ok { sv(want.as_str()) } else { own });
    cfg.insert("saveDirMissing".into(), Value::Bool(!want.is_empty() && !ok));
}

/// config.js lampMove: the style after the one-time move to the Mercury lamp, or None.
pub fn lamp_move(style: Option<&Value>) -> Option<Value> {
    let st = js::spread(style.filter(|s| s.is_object()));
    if st.get("lampMoved") == Some(&Value::Bool(true)) {
        return None;
    }
    let theme = match st.get("theme").and_then(Value::as_str) {
        Some(t) => old_theme(t).unwrap_or(t).to_string(),
        None => "moondust".into(),
    };
    let mut out = st;
    if theme != "moondust" {
        out.insert("lampMoved".into(), Value::Bool(true));
        return Some(Value::Object(out));
    }
    out.insert("theme".into(), sv("mercury"));
    out.insert("lamp".into(), sv("mercury"));
    out.insert("lampMoved".into(), Value::Bool(true));
    Some(Value::Object(out))
}

fn old_theme(t: &str) -> Option<&'static str> {
    Some(match t {
        "system" | "slate" => "moondust",
        "midnight" => "nightside",
        "mousehole-dark" => "otterbend",
        "mousehole-light" => "homestead",
        "paper" => "sandbar",
        "mousewurx-light" => "drydock",
        "mousewurx-dark" => "drydock-night",
        _ => return None,
    })
}

/// config.js onlyBrainEngine. Returns the engines moved away from.
fn only_brain_engine(cfg: &mut Map<String, Value>, m: &Machine, hand_engine: Option<&Value>, hand_be: Option<&Value>) -> Vec<String> {
    let mut moved = vec![];
    if cfg.get("engine").and_then(Value::as_str) == Some("ollama") && hand_engine.and_then(Value::as_str) != Some("ollama") {
        cfg.insert("engine".into(), sv("llamacpp"));
        moved.push("Ollama".to_string());
    }
    let built = m.platform == "win32" || (m.platform == "linux" && m.arch == "x64");
    let lc = ensure(cfg, "llamacpp");
    if built && lc.get("brainEngine") == Some(&Value::Bool(false)) && hand_be != Some(&Value::Bool(false)) {
        lc.insert("brainEngine".into(), Value::Bool(true));
        moved.push("llama.cpp".to_string());
    }
    moved
}

/// brain-move.js moveBobBrains: (models, anything moved).
fn move_bob_brains(cfg: &Map<String, Value>) -> (Value, bool) {
    let mut models = js::spread(cfg.get("models"));
    let mut moved = false;
    let bob_dir = bob_models_dir(cfg);
    let stock = |which: &str| -> String {
        let (id, file) = if which == "small" { ("qwen3.6-35b-a3b-q3", "Qwen3.6-35B-A3B-UD-Q3_K_XL.gguf") } else { ("qwen3.6-35b-a3b", "Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf") };
        let parent = bob_dir.parent().map(Path::to_path_buf).unwrap_or_default();
        [bob_dir.join("coding").join(file), parent.join(id).join(file)].into_iter().find(|p| p.exists() && !part_of(p).exists()).map(|p| ps(&p)).unwrap_or_default()
    };
    let keys: Vec<String> = models.keys().cloned().collect();
    for job in keys {
        let Some(from) = models[&job].as_str() else { continue };
        let Some((size, q)) = bob_file(from) else { continue };
        let squeezed = size == "35" && q.eq_ignore_ascii_case("q3");
        let to = if squeezed { Some(stock("small")).filter(|s| !s.is_empty()).unwrap_or_else(|| stock("full")) } else { Some(stock("full")).filter(|s| !s.is_empty()).unwrap_or_else(|| stock("small")) };
        if to.is_empty() {
            continue;
        }
        models.insert(job, sv(to));
        moved = true;
    }
    (Value::Object(models), moved)
}

fn part_of(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", ps(p)))
}

/// brain-move.js BOB_FILE: /(?:^|[\\/])(28|35)Bob-[^\\/]*?(Q3|Q4)[^\\/]*\.gguf$/i -> (size, quant).
fn bob_file(s: &str) -> Option<(String, String)> {
    let base = s.rsplit(['/', '\\']).next().unwrap_or(s);
    if !(base.len() > 5 && base[base.len() - 5..].eq_ignore_ascii_case(".gguf")) {
        return None;
    }
    let size = &base.get(..2)?;
    if !(*size == "28" || *size == "35") || !base.get(2..6).is_some_and(|b| b.eq_ignore_ascii_case("bob-")) {
        return None;
    }
    let rest = &base[6..base.len() - 5];
    let up = rest.to_ascii_uppercase();
    let i = match (up.find("Q3"), up.find("Q4")) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        _ => return None,
    };
    Some((size.to_string(), rest[i..i + 2].to_string()))
}

pub fn bob_models_dir(cfg: &Map<String, Value>) -> PathBuf {
    match cfg.get("bobModelsDir").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => Path::new(cfg.get("agentDir").and_then(Value::as_str).unwrap_or("")).join("models").join("bob"),
    }
}

/// config.js nativeHearing.
fn native_hearing(cfg: &Map<String, Value>, gemma: bool) -> Option<Value> {
    let c = Value::Object(cfg.clone());
    let p = at(&c, &["stt", "provider"]);
    if is_true(cfg.get("useOllama")) || cfg.get("engine").and_then(Value::as_str) == Some("ollama") {
        return None;
    }
    if !(p.is_none() || p.and_then(Value::as_str).is_some_and(|s| s == "ollama" || s.is_empty())) {
        return None;
    }
    let dir = bob_models_dir(cfg);
    let found = ["ggml-base.en.bin", "ggml-large-v3-turbo-q5_0.bin"].iter().map(|f| dir.join("voice").join(f)).find(|f| f.exists() && !part_of(f).exists());
    if let Some(f) = found {
        return Some(json!({ "provider": "whispercpp", "model": ps(&f) }));
    }
    if gemma {
        return Some(json!({ "provider": "brainengine", "model": "gemma4-e4b" }));
    }
    Some(json!({ "provider": "whispercpp" }))
}

// ---------------------------------------------------------------- catalogue files

/// models.js saveNameOf.
fn save_name_of(f: &Value) -> String {
    if let Some(s) = get(f, "saveAs").and_then(Value::as_str) {
        let mut cs = s.chars();
        let first_ok = cs.next().is_some_and(word);
        if first_ok && js::chars_ok(s, 1, 151, |c| word(c) || matches!(c, '.' | '+' | '-')) {
            return s.to_string();
        }
    }
    file_name_of(get(f, "url").and_then(Value::as_str).unwrap_or(""))
}
use js::word;

/// models.js fileNameOf: the last part of a link's path, decoded.
pub fn file_name_of(url: &str) -> String {
    let no_frag = url.split('#').next().unwrap_or("");
    let path = no_frag.split('?').next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    percent_decode(last)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (b.get(i + 1).and_then(|c| (*c as char).to_digit(16)), b.get(i + 2).and_then(|c| (*c as char).to_digit(16))) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// llamacpp.js catalogFileFor: where a shipped catalogue brain's files are here, or None.
pub fn catalog_file_for(cfg: &Map<String, Value>, id: &str) -> Option<Map<String, Value>> {
    if id.is_empty() || !id.chars().all(|c| word(c) || matches!(c, '.' | ':' | '/' | '-')) {
        return None;
    }
    let models = catalog().get("models")?.as_array()?;
    let e = models.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(id)).or_else(|| {
        models.iter().find(|m| {
            m.get("ollama").and_then(Value::as_str).filter(|o| !o.is_empty()).is_some_and(|o| o == id || format!("{o}:latest") == id || o == format!("{id}:latest"))
        })
    })?;
    let files = e.get("files")?.as_array()?;
    let f = files.iter().find(|x| x.get("role").and_then(Value::as_str) == Some("gguf"))?;
    let root = bob_models_dir(cfg);
    let mut dirs = vec![string(e.get("category"))];
    if let Ok(rd) = std::fs::read_dir(&root) {
        let mut names: Vec<String> = rd.flatten().filter(|d| d.file_type().is_ok_and(|t| t.is_dir())).map(|d| d.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        dirs.extend(names);
    }
    let find = |x: &Value| -> Option<String> {
        let name = save_name_of(x);
        dirs.iter().map(|d| root.join(d).join(&name)).find(|p| p.exists() && !part_of(p).exists()).map(|p| ps(&p)).or_else(|| id_folder_file(cfg, e, x))
    };
    let data = cfg.get("dataDir").and_then(Value::as_str).unwrap_or("").to_string();
    let scanned = |x: &Value, near: Option<&str>| -> Option<String> {
        if data.is_empty() {
            return None;
        }
        let found = js::read_json_strict(&Path::new(&data).join("model-scan.json"))?;
        let mut alt = vec![save_name_of(x).to_lowercase()];
        alt.extend(js::concat_list(get(x, "aka")).iter().map(|n| string(Some(n)).to_lowercase()));
        let list = js::concat_list(get(&found, "files"));
        list.iter()
            .find(|y| {
                let Some(p) = get(y, "path").and_then(Value::as_str).filter(|p| !p.is_empty()) else { return false };
                let name = if truthy(get(y, "name")) { string(get(y, "name")) } else { Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
                let near_ok = near.is_none_or(|n| {
                    let a = ps(&js::resolve(Path::new(p).parent().unwrap_or(Path::new("")))).to_lowercase();
                    let b = ps(&js::resolve(Path::new(n).parent().unwrap_or(Path::new("")))).to_lowercase();
                    a == b
                });
                alt.contains(&name.to_lowercase()) && near_ok && Path::new(p).exists() && !part_of(Path::new(p)).exists()
            })
            .and_then(|y| get(y, "path").and_then(Value::as_str).map(String::from))
    };
    let mut from_scan = false;
    let mut file = find(f);
    if file.is_none() {
        file = scanned(f, None);
        from_scan = file.is_some();
    }
    let file = file?;
    let pj = files.iter().find(|x| x.get("role").and_then(Value::as_str) == Some("mmproj"));
    let mmproj = pj.and_then(|pj| if from_scan { scanned(pj, Some(&file)) } else { find(pj).or_else(|| scanned(pj, Some(&file))) });
    let mut out = Map::new();
    out.insert("gguf".into(), sv(file));
    if let Some(mp) = mmproj {
        out.insert("mmproj".into(), sv(mp));
    }
    Some(out)
}

/// models.js idFolderFile.
fn id_folder_file(cfg: &Map<String, Value>, entry: &Value, f: &Value) -> Option<String> {
    let id = get(entry, "id").and_then(Value::as_str).filter(|s| !s.is_empty() && s.chars().all(|c| word(c) || c == '.' || c == '-'))?;
    let url = get(f, "url").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let dir = bob_models_dir(cfg).parent().map(Path::to_path_buf).unwrap_or_default().join(id);
    let mut names = vec![save_name_of(f)];
    let n2 = file_name_of(url);
    if !names.contains(&n2) {
        names.push(n2);
    }
    for name in names {
        let p = dir.join(&name);
        if part_of(&p).exists() {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&p) else { continue };
        let bytes = number(get(f, "bytes"));
        if truthy(get(f, "bytes")) && meta.len() as f64 != bytes {
            continue;
        }
        return Some(ps(&p));
    }
    None
}

// ---------------------------------------------------------------- clean: the keys settings.json may set

pub fn setting_keys() -> &'static Vec<String> {
    static K: OnceLock<Vec<String>> = OnceLock::new();
    K.get_or_init(|| {
        let mut k = str_list(&tables()["settingKeys"]);
        // Lightsmith's own settings, which Bob's tables don't have.
        k.extend(LIGHTSMITH_KEYS.iter().map(|s| s.to_string()));
        k
    })
}

/// Settings only Lightsmith has (Bob's generated tables don't list them).
/// "extraWriteRoots" is Bob PR 489's, newer than the tables.
const LIGHTSMITH_KEYS: &[&str] = &[crate::cloud_brains::SWITCH, crate::knowledge::SWITCH, crate::looked_up::SWITCH, "knowledgePacks", crate::library_embed::SETTING, crate::skills::SWITCH, "extraWriteRoots", "defaultJobTimeoutMinutes", "reviewServer", "labCouncil", "headLimits", "cloudKeyFiles", "gameSwitch", "gamingBrainFor"];

/// review-server.js cleanReviewServer: { url, model, name } for a reviewer on another computer, or null. A bare
/// address gets http:// and /v1; any other scheme is refused.
pub fn clean_review_server(v: Option<&Value>) -> Value {
    let Some(x) = v.filter(|x| x.is_object()) else { return Value::Null };
    let mut url = js::string_or_empty(x.get("url")).trim().trim_end_matches('/').to_string();
    if url.is_empty() {
        return Value::Null;
    }
    let lower = url.to_ascii_lowercase();
    let schemed = lower.find("://").is_some_and(|i| i > 0 && lower[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) && lower.starts_with(|c: char| c.is_ascii_alphabetic()));
    if schemed && !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Value::Null;
    }
    if !schemed {
        url = format!("http://{url}");
    }
    let after = &url[url.find("://").unwrap() + 3..];
    let (host, path) = after.split_at(after.find('/').unwrap_or(after.len()));
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || "?#".contains(c)) || path.chars().any(|c| c.is_whitespace() || "?#".contains(c)) {
        return Value::Null;
    }
    let tail = url.rsplit('/').next().unwrap_or("");
    if !(tail.len() > 1 && tail.starts_with('v') && tail[1..].bytes().all(|b| b.is_ascii_digit()) && path.len() > 1) {
        url.push_str("/v1");
    }
    let tidy = |v: Option<&Value>, n: usize| {
        let t: String = js::string_or_empty(v).chars().filter(|c| (*c as u32) > 0x1f && !"<>{}\"`\\".contains(*c)).collect();
        js::slice(&t.split_whitespace().collect::<Vec<_>>().join(" "), n)
    };
    let name = tidy(x.get("name"), 40);
    json!({ "url": url, "model": tidy(x.get("model"), 120), "name": if name.is_empty() { "my review computer".to_string() } else { name } })
}

/// Bob PR 489 (config.js cleanExtraWriteRoots): full paths only, no control characters, under 260 characters, at most
/// 30, each resolved to its real path (so ".." and a link are followed before anything is compared), no repeats.
/// Bob PR 489 defaultJobTimeoutMinutes: a whole number of minutes from 1 to 480, or None.
pub fn job_timeout_minutes(v: Option<&Value>) -> Option<i64> {
    let n = number(v);
    (n.is_finite() && (1.0..=480.0).contains(&n)).then(|| js::round(n) as i64)
}

pub fn clean_extra_write_roots(v: Option<&Value>) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for r in js::concat_list(v.filter(|x| truthy(Some(x)))).iter().take(30) {
        let Some(s) = r.as_str() else { continue };
        let s: String = s.chars().filter(|c| (*c as u32) >= 0x20).collect();
        let s = s.trim();
        let b = s.as_bytes();
        let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\');
        if s.is_empty() || s.encode_utf16().count() >= 260 || !(js::is_abs(s) || drive) {
            continue;
        }
        let p = js::resolve(Path::new(s));
        let p = if p.exists() { js::real(&p) } else { p };
        let p = pv(&p);
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Value::Array(out)
}
pub fn extra_switches() -> Vec<String> {
    str_list(&tables()["extraSwitches"])
}

/// config.js clean: only the keys the window may set, each cleaned.
pub fn clean(patch: &Value, m: &Machine) -> Map<String, Value> {
    let mut out = Map::new();
    for k in setting_keys() {
        if let Some(v) = get(patch, k) {
            out.insert(k.clone(), v.clone());
        }
    }
    let has = |o: &Map<String, Value>, k: &str| o.contains_key(k);
    macro_rules! set {
        ($k:expr, $f:expr) => {
            if has(&out, $k) {
                let v = out.get($k).cloned();
                #[allow(clippy::redundant_closure_call)]
                let nv: Value = ($f)(v.as_ref());
                out.insert($k.into(), nv);
            }
        };
    }
    let on = |v: Option<&Value>| Value::Bool(is_true(v));
    let not_off = |v: Option<&Value>| Value::Bool(not_false(v));
    if truthy(out.get("llamacpp")) {
        let mut lc = clean_llamacpp(out.get("llamacpp"));
        lc.shift_remove("exe");
        lc.shift_remove("preArgs");
        out.insert("llamacpp".into(), Value::Object(lc));
    }
    set!("sessionCtx", |v: Option<&Value>| {
        let sc = js::or(v, &Value::Null).clone();
        let mut o = Map::new();
        for k in ["normal", "art", "coding", "office", "deep", "light"] {
            if let Some(x) = get(&sc, k) {
                o.insert(k.into(), if crate::place::CTX_CHOICES.iter().any(|c| x.as_f64() == Some(*c as f64)) { x.clone() } else { Value::Null });
            }
        }
        Value::Object(o)
    });
    if let Some(sd) = at(&Value::Object(out.clone()), &["painter", "sdcpp"]).filter(|v| truthy(Some(v))).cloned() {
        let mut p = js::spread(out.get("painter"));
        let mut s = js::spread(Some(&sd));
        s.shift_remove("exe");
        s.shift_remove("preArgs");
        p.insert("sdcpp".into(), Value::Object(s));
        out.insert("painter".into(), Value::Object(p));
    }
    set!("extraWriteRoots", clean_extra_write_roots);
    // Bob Dec 17 (review-server.js): a reviewer on another computer, or null.
    set!("reviewServer", clean_review_server);
    // Bob PR 489: the job time limit's minutes, 1 to 480; anything else is dropped.
    if has(&out, "defaultJobTimeoutMinutes") {
        match job_timeout_minutes(out.get("defaultJobTimeoutMinutes")) {
            Some(m) => {
                out.insert("defaultJobTimeoutMinutes".into(), num(m as f64));
            }
            None => {
                out.shift_remove("defaultJobTimeoutMinutes");
            }
        }
    }
    set!("brainMode", |v: Option<&Value>| sv(if js::str_in(v, &["always"]).is_some() { "always" } else { "wake" }));
    set!("ollamaKeepAlive", |v: Option<&Value>| {
        let s = string(v);
        let ok = s == "-1" || (s.len() >= 2 && s[..s.len() - 1].bytes().all(|b| b.is_ascii_digit()) && matches!(s.as_bytes()[s.len() - 1], b's' | b'm' | b'h'));
        if ok {
            sv(s)
        } else {
            undef()
        }
    });
    for k in ["oneBrain", "useOllama", "allTools", "memoryRecall", "resumeJobs", "planFirst", "quickOnCpu", "brainCtxOn", "brainCtxStretch"] {
        set!(k, on);
    }
    set!("brainCtx", |v: Option<&Value>| Value::Object(clean_name_map(v, |n| if n.is_null() { Some(Value::Null) } else { crate::place::all_ctx().any(|c| n.as_f64() == Some(c as f64)).then(|| n.clone()) })));
    set!("brainPlace", |v: Option<&Value>| {
        Value::Object(clean_name_map(v, |p| {
            if !p.is_object() {
                return None;
            }
            let mut row = Map::new();
            row.insert("mode".into(), sv(if get(p, "mode").and_then(Value::as_str) == Some("hand") { "hand" } else { "auto" }));
            if let Some(n) = js::int_of(get(p, "cpuMoe")).filter(|n| (0.0..=200.0).contains(n)) {
                row.insert("cpuMoe".into(), num(n));
            }
            Some(Value::Object(row))
        }))
    });
    set!("chatWhileBusy", not_off);
    set!("mootBeside", on);
    if has(&out, "apuHoldbackGB") {
        let v = js::round(number(out.get("apuHoldbackGB")) * 2.0) / 2.0;
        if v.is_finite() && (0.0..=8.0).contains(&v) {
            out.insert("apuHoldbackGB".into(), num(v));
        } else {
            out.shift_remove("apuHoldbackGB");
        }
    }
    set!("netReview", on);
    set!("lockSecrets", not_off);
    set!("webSearch", on);
    set!(crate::cloud_brains::SWITCH, on);
    set!(crate::knowledge::SWITCH, not_off);
    set!(crate::looked_up::SWITCH, not_off);
    // The knowledge library's ticked-off packs (library.rs): only {"<pack id>": false} is kept.
    set!("knowledgePacks", |v: Option<&Value>| {
        let mut o = Map::new();
        for (k, x) in v.and_then(Value::as_object).into_iter().flatten() {
            if crate::library::valid_id(k) && x == &Value::Bool(false) {
                o.insert(k.clone(), Value::Bool(false));
            }
        }
        Value::Object(o)
    });
    // Meaning search's embedding model (library_embed.rs): a model name or file; blank is off.
    set!(crate::library_embed::SETTING, |v: Option<&Value>| {
        let t = trim(v.and_then(Value::as_str).unwrap_or(""));
        sv(if t.chars().count() <= 400 && !t.contains(['\n', '\r']) { t } else { "" })
    });
    set!(crate::skills::SWITCH, on);
    set!("traceLog", |v: Option<&Value>| {
        let mb = number(v.and_then(|x| get(x, "maxMB")));
        let sizes: Vec<f64> = tables()["traceSizes"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        json!({ "on": is_true(v.and_then(|x| get(x, "on"))), "maxMB": if sizes.contains(&mb) { num(mb) } else { json!(1024) }, "details": is_true(v.and_then(|x| get(x, "details"))) })
    });
    set!("noInternet", |v: Option<&Value>| no_internet_of(v));
    set!("privateWeb", |v: Option<&Value>| clean_private_web(v));
    set!("searchBackup", |v: Option<&Value>| clean_search_backup(v));
    set!("backup", |v: Option<&Value>| clean_backup(v));
    for k in ["quantPicker", "naughtyList", "hfGated"] {
        set!(k, on);
    }
    set!("catalogUpdates", not_off);
    set!("ownModels", |v: Option<&Value>| Value::Array(clean_own_models(v)));
    set!("computerLab", not_off);
    set!("labConsole", on);
    set!("labForgeStart", on);
    set!("labCouncil", on);
    set!("labEngine", |v: Option<&Value>| sv(js::str_in(v, &["brainengine", "llamacpp"]).unwrap_or("")));
    set!("labExtras", |v: Option<&Value>| {
        let mut o = Map::new();
        for k in ["hoverWords", "tellPhone", "saveQuestions"] {
            o.insert(k.into(), Value::Bool(is_true(v.and_then(|x| get(x, k)))));
        }
        Value::Object(o)
    });
    for k in ["labRecheck", "labPro", "labLessons"] {
        set!(k, on);
    }
    set!("qwenPresets", |v: Option<&Value>| clean_presets(v));
    set!("selfWork", |v: Option<&Value>| clean_self_work(v));
    set!("howtos", on);
    set!("wantsAsked", on);
    for k in extra_switches() {
        set!(k.as_str(), on);
    }
    set!("engineTuning", |v: Option<&Value>| saved_tuning(&clean_tuning(v)));
    set!("brainMemType", |v: Option<&Value>| {
        Value::Object(clean_name_map(v, |t| js::str_in(Some(t), &["standard", "sharp", "small", "smallest", "progressive", "progressive2", "progressive83", "progressive84"]).map(sv)))
    });
    set!("readingSpeed", |v: Option<&Value>| sv(js::str_in(v, READING_PICKS).unwrap_or("normal")));
    if has(&out, "turboMem") && js::str_in(out.get("turboMem"), TURBO_MEMS).is_none() {
        out.shift_remove("turboMem");
    }
    for k in ["turboExperts", "turboStandins", "turboDriveStandins", "turboKeepGuesses", "turboSink"] {
        if has(&out, k) && !out[k].is_boolean() {
            out.shift_remove(k);
        }
    }
    set!("hotExpertsGB", |v: Option<&Value>| clean_hot_gb(v));
    set!("hotExpertsCopy", |v: Option<&Value>| {
        let mut o = Map::new();
        if let Some(Value::Object(src)) = v {
            for (k, x) in src {
                if js::len16(k) <= 300 && x.is_boolean() && o.len() < 200 {
                    o.insert(k.clone(), x.clone());
                }
            }
        }
        Value::Object(o)
    });
    set!("readingFor", |v: Option<&Value>| Value::Object(clean_name_map(v, |t| js::str_in(Some(t), READING_PICKS).map(sv))));
    set!("stopWords", not_off);
    set!("answerMidJob", not_off);
    set!("quickSeesJob", on);
    set!("jobHelps", |v: Option<&Value>| clean_job_helps(v));
    set!("editOwn", on);
    for k in ["guppiNotes", "patchesSteps", "statusJokes", "thinkBubble", "chatRedo"] {
        set!(k, not_off);
    }
    for k in ["quickNotes", "smartNotes", "docTools", "docMeaning", "memorySources", "memoryExpiry", "memoryWhere", "docFresh", "docPlaces", "weeklyDigest"] {
        set!(k, on);
    }
    set!("notesFolders", |v: Option<&Value>| Value::Array(clean_notes_folders(v)));
    for k in ["chatFiles", "talkOver", "talkWithBob"] {
        set!(k, on);
    }
    set!("talkCloud", |v: Option<&Value>| sv(if js::str_in(v, &["xai"]).is_some() { "xai" } else { "off" }));
    set!("talkCloudVoice", |v: Option<&Value>| sv(js::str_in(v, &["eve", "ara", "rex"]).unwrap_or("eve")));
    for k in ["readDocs", "netVoices"] {
        set!(k, on);
    }
    set!("netVoiceMap", |v: Option<&Value>| clean_voice_map(v));
    for k in ["carryIn", "netFiles", "phoneGlance"] {
        set!(k, on);
    }
    set!("chatHeads", |v: Option<&Value>| clean_chat_heads(v));
    set!("headLimits", crate::chat_heads::clean_limits);
    set!("cloudKeyFiles", crate::chat_heads::clean_key_files);
    for k in ["netOverlay", "mathView", "shortcuts", "docView"] {
        set!(k, on);
    }
    set!("toolRecord", not_off);
    set!("toolSets", not_off);
    set!("soloEffort", on);
    set!("factsFirst", |v: Option<&Value>| sv(js::str_in(v, &["high", "all", "off"]).unwrap_or("off")));
    set!("readFirst", on);
    set!("stepThinking", not_off);
    set!("toolLearning", on);
    set!("chatPresets", on);
    set!("presetList", |v: Option<&Value>| Value::Array(crate::brains::clean_preset_list(v)));
    for k in ["crashCatcher", "safeStart", "settingsUndo", "weeklyReport", "quietHours", "globalAsk", "chatPlaces", "contextNoReload", "quickFollowUps", "tryFromHere", "pinMessages", "guestChat", "fadeChat", "amnesiaOffer", "amnesiaMade", "amnesiaAutoOff"] {
        set!(k, |v: Option<&Value>| clean_harness(k, v));
    }
    for k in ["readableFont", "profilesOn", "todayCard", "focusTimer", "receipts", "updateTour", "trayDot"] {
        set!(k, on);
    }
    set!("textSize", |v: Option<&Value>| clean_text_size(v));
    set!("todayPlace", |v: Option<&Value>| sv(clean_place(v)));
    set!("tourSeen", |v: Option<&Value>| sv(v.and_then(Value::as_str).filter(|s| tour_version(s)).unwrap_or("")));
    for k in ["promptMenu", "sandboxCode"] {
        set!(k, on);
    }
    for k in ["parts3d", "model3d"] {
        set!(k, on);
    }
    for k in ["tray", "lookIcon", "ownBar"] {
        set!(k, not_off);
    }
    set!("houseStyle", |v: Option<&Value>| clean_house_style(v));
    set!("projectList", |v: Option<&Value>| Value::Array(clean_projects(v)));
    set!("saveDir", |v: Option<&Value>| sv(clean_dir(v)));
    set!("saveDirsUsed", |v: Option<&Value>| {
        Value::Array(js::concat_list(v).iter().map(|d| clean_dir(Some(d))).filter(|d| !d.is_empty()).take(10).map(sv).collect())
    });
    set!("defaultProject", |v: Option<&Value>| sv(v.and_then(Value::as_str).map(|s| js::slice(s, 60)).unwrap_or_default()));
    set!("gamingCard", |v: Option<&Value>| sv(js::str_in(v, &["auto", "never", "always"]).unwrap_or("auto")));
    for k in ["readyWhileTyping", "gamesFirst", "pictureFit"] {
        set!(k, on);
    }
    set!("sessionBy", |v: Option<&Value>| sv(if js::str_in(v, &["bob"]).is_some() { "bob" } else { "you" }));
    set!("gamingLock", on);
    set!("autoSession", not_off);
    set!("gameSwitch", not_off);
    // Dec 6: the plugins that keep the Gaming brain while Single model is on (config.js gamingBrainFor).
    set!("gamingBrainFor", |v: Option<&Value>| {
        let ok = |k: &str| (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
        json!(v.and_then(Value::as_object).into_iter().flatten().filter(|(k, on)| ok(k) && **on == Value::Bool(true)).map(|(k, _)| (k.clone(), json!(true))).collect::<Map<String, Value>>())
    });
    set!("pictureNoWait", not_off);
    set!("updates", |v: Option<&Value>| json!({ "autoCheck": is_true(v.and_then(|x| get(x, "autoCheck"))) }));
    set!("engineUpdates", |v: Option<&Value>| json!({ "auto": not_false(v.and_then(|x| get(x, "auto"))) }));
    set!("housekeeping", |v: Option<&Value>| clean_housekeeping(js::or(v, &json!({}))));
    set!("checkins", |v: Option<&Value>| clean_checkins(js::or(v, &json!({}))));
    set!("games", |v: Option<&Value>| {
        let g = js::or(v, &Value::Null);
        let s = |k: &str| get(g, k).and_then(Value::as_str);
        json!({
            "brain": if s("brain") == Some("main") { "main" } else { "quick" },
            "talk": s("talk").filter(|t| ["every", "some", "end"].contains(t)).unwrap_or("every"),
            "keep": is_true(get(g, "keep")),
            "kid": is_true(get(g, "kid"))
        })
    });
    set!("adventure", |v: Option<&Value>| clean_adventure(js::or(v, &Value::Null)));
    set!("hands", |v: Option<&Value>| clean_hands(js::or(v, &json!({}))));
    set!("quarantine", |v: Option<&Value>| json!({ "on": is_true(v.and_then(|x| get(x, "on"))) }));
    set!("downloads", |v: Option<&Value>| {
        let d = js::or(v, &Value::Null);
        let pieces = number(Some(js::nullish(get(d, "pieces"), &json!(4))));
        json!({ "concurrent": if number(get(d, "concurrent")) == 2.0 { 2 } else { 1 }, "resumeOnStart": is_true(get(d, "resumeOnStart")), "pieces": if [0.0, 4.0, 8.0].contains(&pieces) { num(pieces) } else { json!(4) } })
    });
    set!("session", |v: Option<&Value>| sv(js::str_in(v, &["normal", "art", "coding", "office", "light"]).unwrap_or("normal")));
    set!("sessionBrains", |v: Option<&Value>| {
        let sb = js::or(v, &Value::Null);
        let mut o = Map::new();
        for k in ["small", "gaming", "coding", "office", "deep"] {
            if let Some(s) = get(sb, k).and_then(Value::as_str) {
                if s.is_empty() || plain_name(s, 100) {
                    o.insert(k.into(), sv(s));
                }
            }
        }
        if o.get("gaming").and_then(Value::as_str).is_some_and(|g| g.to_lowercase().contains("e4b")) {
            o.shift_remove("gaming");
        }
        Value::Object(o)
    });
    set!("activeModels", |v: Option<&Value>| {
        let mut o = Map::new();
        if let Some(Value::Object(a)) = v.filter(|x| truthy(Some(x))) {
            for (k, x) in a.iter().filter(|(k, x)| plain_name(k, 100) && x.is_boolean()).take(300) {
                o.insert(k.clone(), x.clone());
            }
        }
        Value::Object(o)
    });
    set!("catalogRemoved", |v: Option<&Value>| clean_removed(v));
    set!("catalogAdded", |v: Option<&Value>| Value::Array(clean_added(v)));
    set!("catalogAddedGot", |v: Option<&Value>| clean_removed(v));
    set!("style", |v: Option<&Value>| clean_style(v));
    set!("language", |v: Option<&Value>| sv(js::str_in(v, &["en", "fr", "es"]).unwrap_or("en")));
    set!("catName", |v: Option<&Value>| match v.and_then(Value::as_str) {
        Some(s) => {
            let t = trim(s);
            if js::chars_ok(t, 1, 24, |c| js::letter_or_digit(c) || matches!(c, '\'' | ' ' | '.' | '-')) {
                sv(t)
            } else {
                undef()
            }
        }
        None => undef(),
    });
    if truthy(out.get("workshop")) {
        let w = out["workshop"].clone();
        let mut o = Map::new();
        if let Some(b) = get(&w, "enabled").filter(|x| x.is_boolean()) {
            o.insert("enabled".into(), b.clone());
        }
        if let Some(p) = js::int_of(get(&w, "port")).filter(|p| (1024.0..=65535.0).contains(p)) {
            o.insert("port".into(), num(p));
        }
        out.insert("workshop".into(), Value::Object(o));
    }
    if truthy(out.get("tts")) {
        let t = out["tts"].clone();
        let mut o = Map::new();
        if let Some(p) = js::str_in(get(&t, "provider"), &["piper", "kokoro", "chatterbox", ""]) {
            o.insert("provider".into(), sv(p));
        }
        for k in ["model", "config", "voices", "ref"] {
            if let Some(s) = get(&t, k).filter(|x| x.is_string()) {
                o.insert(k.into(), s.clone());
            }
        }
        if let Some(v) = get(&t, "voice").and_then(Value::as_str).filter(|v| kokoro_voice_like(v, 20)) {
            o.insert("voice".into(), sv(v));
        }
        if let Some(s) = get(&t, "speed").and_then(Value::as_f64) {
            o.insert("speed".into(), num(s.clamp(0.5, 2.0)));
        }
        if let Some(w) = get(&t, "windowsVoice").and_then(Value::as_str) {
            let ok = js::chars_ok(w, 0, 100, |c| word(c) || matches!(c, ' ' | '.' | ',' | '(' | ')' | '\'' | '-'));
            o.insert("windowsVoice".into(), sv(if ok { w } else { "" }));
        }
        out.insert("tts".into(), Value::Object(o));
    }
    if truthy(out.get("cloudHelpers")) {
        let mut ch = Map::new();
        if let Some(Value::Object(src)) = out.get("cloudHelpers") {
            for (id, v) in src {
                if !(js::chars_ok(id, 2, 20, |c| c.is_ascii_lowercase())) || !v.is_object() {
                    continue;
                }
                let mut row = Map::new();
                if let Some(b) = get(v, "enabled").filter(|x| x.is_boolean()) {
                    row.insert("enabled".into(), b.clone());
                }
                if let Some(mdl) = get(v, "model").and_then(Value::as_str).filter(|s| plain_name(s, 100)) {
                    row.insert("model".into(), sv(mdl));
                }
                ch.insert(id.clone(), Value::Object(row));
            }
        }
        out.insert("cloudHelpers".into(), Value::Object(ch));
    }
    // rentals: passed on as saved (see the note at the top).
    if truthy(out.get("maestro")) {
        let mut mo = js::spread(out.get("maestro"));
        mo.shift_remove("url");
        mo.shift_remove("outputsDir");
        out.insert("maestro".into(), Value::Object(mo));
    }
    if truthy(out.get("stt")) {
        let mut so = js::spread(out.get("stt"));
        for k in ["url", "apiKey", "apiKeyEnv"] {
            so.shift_remove(k);
        }
        out.insert("stt".into(), Value::Object(so));
    }
    let _ = m;
    out
}

pub const READING_PICKS: &[&str] = &["normal", "faster", "fastest", "auto"];
pub const TURBO_MEMS: &[&str] = &["smallest", "small", "progressive", "progressive2", "progressive83", "progressive84", "progressive82"];

use js::plain_name;

/// `/^[a-z]{2}_[a-z]{2,max}$/`, a Kokoro voice name.
fn kokoro_voice_like(v: &str, max: usize) -> bool {
    let Some((a, b)) = v.split_once('_') else { return false };
    a.len() == 2 && a.bytes().all(|c| c.is_ascii_lowercase()) && (2..=max).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_lowercase())
}

fn tour_version(s: &str) -> bool {
    let p: Vec<&str> = s.split('.').collect();
    p.len() == 3 && p.iter().all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
}

/// The pattern most per-brain maps share: up to 64 entries, keys 1 to 200 UTF-16 units with no control characters.
fn clean_name_map(v: Option<&Value>, f: impl Fn(&Value) -> Option<Value>) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(Value::Object(src)) = v {
        for (k, x) in src.iter().take(64) {
            if k.is_empty() || js::len16(k) > 200 || js::has_control(k) {
                continue;
            }
            if let Some(y) = f(x) {
                out.insert(k.clone(), y);
            }
        }
    }
    out
}

/// config.js cleanRemoved.
pub(crate) fn clean_removed(v: Option<&Value>) -> Value {
    let list = v.and_then(Value::as_array).cloned().unwrap_or_default();
    let ok = list.into_iter().filter(|k| k.as_str().is_some_and(|s| plain_name(s, 100)));
    Value::Array(unique(ok.collect()).into_iter().take(500).collect())
}

// llama.cpp speed settings: flags and plain values only, never a path.
fn arg_ok(s: &str) -> bool {
    let flag = {
        let t = s.strip_prefix("--").or_else(|| s.strip_prefix('-'));
        t.is_some_and(|t| {
            let mut c = t.chars();
            c.next().is_some_and(|f| f.is_ascii_lowercase()) && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '-')
        })
    };
    flag || js::chars_ok(s, 1, 40, |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | ',' | '+' | '-'))
}
fn clean_args(a: Option<&Value>) -> Value {
    match a {
        Some(Value::Array(a)) => Value::Array(a.iter().filter(|x| x.as_str().is_some_and(arg_ok)).take(40).cloned().collect()),
        _ => undef(),
    }
}

/// config.js cleanLlamacpp.
fn clean_llamacpp(lc: Option<&Value>) -> Map<String, Value> {
    let mut out = js::spread(lc);
    if out.contains_key("args") {
        let a = clean_args(out.get("args"));
        out.insert("args".into(), a);
    }
    if truthy(out.get("modelArgs")) && matches!(out.get("modelArgs"), Some(Value::Object(_) | Value::Array(_))) {
        let src = js::spread(out.get("modelArgs"));
        let mut m = Map::new();
        for (k, v) in src {
            if plain_name(&k, 100) {
                let c = if v.is_null() { Value::Null } else { clean_args(Some(&v)) };
                m.insert(k, c);
            }
        }
        out.insert("modelArgs".into(), Value::Object(m));
    }
    for k in ["threads", "batch", "ubatch", "ctx"] {
        if out.contains_key(k) {
            let ok = js::int_of(out.get(k)).filter(|n| *n > 0.0 && *n <= 1_048_576.0);
            out.insert(k.into(), ok.map(num).unwrap_or(Value::Null));
        }
    }
    if out.contains_key("fit") {
        let f = if out["fit"].is_boolean() { out["fit"].clone() } else { Value::Null };
        out.insert("fit".into(), f);
    }
    if out.contains_key("noEyes") {
        let v = match out.get("noEyes") {
            Some(Value::Array(a)) => Value::Array(unique(a.iter().filter(|x| x.as_str().is_some_and(|s| plain_name(s, 100))).cloned().collect()).into_iter().take(200).collect()),
            _ => json!([]),
        };
        out.insert("noEyes".into(), v);
    }
    if out.contains_key("expertsPerWord") {
        let v = clean_per_word_map(out.get("expertsPerWord"));
        out.insert("expertsPerWord".into(), v);
    }
    if out.contains_key("brainEngine") {
        let v = not_false(out.get("brainEngine"));
        out.insert("brainEngine".into(), Value::Bool(v));
    }
    if out.contains_key("loadMode") {
        let v = if out.get("loadMode").and_then(Value::as_str) == Some("mmap") { "mmap" } else { "auto" };
        out.insert("loadMode".into(), sv(v));
    }
    if out.contains_key("draft") {
        let d = js::or(out.get("draft"), &Value::Null).clone();
        let model = get(&d, "model").and_then(Value::as_str).filter(|s| js::chars_ok(s, 1, 260, |c| word(c) || matches!(c, '.' | ':' | '/' | '\\' | ' ' | '-'))).unwrap_or("");
        let int_in = |k: &str, lo: f64, hi: f64, def: i64| js::int_of(get(&d, k)).filter(|n| *n >= lo && *n <= hi).map(num).unwrap_or(json!(def));
        let draft = json!({ "enabled": not_false(get(&d, "enabled")), "model": model, "max": int_in("max", 1.0, 64.0, 16), "min": int_in("min", 0.0, 16.0, 1), "ngld": int_in("ngld", 0.0, 999.0, 99) });
        out.insert("draft".into(), draft);
    }
    if out.contains_key("turbo") {
        let mut t = Map::new();
        let src = if is_obj(out.get("turbo")) || matches!(out.get("turbo"), Some(Value::Array(_))) { js::spread(out.get("turbo")) } else { Map::new() };
        for (k, v) in src.into_iter().take(64) {
            if !plain_name(&k, 100) {
                continue;
            }
            if v.is_null() {
                t.insert(k, Value::Null);
                continue;
            }
            if !matches!(v, Value::Object(_) | Value::Array(_)) {
                continue;
            }
            let draft = get(&v, "draft").and_then(Value::as_str).filter(|d| plain_name(d, 100) && *d != k).unwrap_or("");
            let mtp = is_true(get(&v, "mtp"));
            if draft.is_empty() && !mtp {
                continue;
            }
            let max = js::int_of(get(&v, "max")).filter(|n| (1.0..=32.0).contains(n)).map(num).unwrap_or(json!(8));
            t.insert(k, json!({ "on": is_true(get(&v, "on")), "draft": if mtp { "" } else { draft }, "mtp": mtp, "max": max }));
        }
        out.insert("turbo".into(), Value::Object(t));
    }
    out
}

/// experts-per-word.js cleanPerWord; Err for a value that can't be one.
fn clean_per_word(v: &Value) -> Result<Value, ()> {
    let mut v = v.clone();
    if v.is_null() || v.as_str() == Some("") || v.as_f64() == Some(0.0) {
        return Ok(Value::Null);
    }
    if let Some(s) = v.as_str() {
        let t = trim(s);
        if t.is_empty() {
            return Ok(Value::Null);
        }
        if !t.chars().all(|c| c.is_ascii_digit() || c == ',' || js::is_js_space(c)) {
            return Err(());
        }
        let parts: Vec<Value> = t.split(|c: char| c == ',' || js::is_js_space(c)).filter(|p| !p.is_empty()).map(|p| num(js::str_number(p))).collect();
        v = if parts.len() == 1 { parts[0].clone() } else { Value::Array(parts) };
    }
    let one = |n: &Value| -> Result<f64, ()> {
        if n.is_null() || n.as_f64() == Some(0.0) {
            return Ok(0.0);
        }
        match js::int_of(Some(n)) {
            Some(x) if (0.0..=1024.0).contains(&x) => Ok(x),
            _ => Err(()),
        }
    };
    if let Value::Array(a) = &v {
        if a.is_empty() || a.len() > 512 {
            return Err(());
        }
        let list: Vec<f64> = a.iter().map(one).collect::<Result<_, _>>()?;
        if list.iter().all(|n| *n == 0.0) {
            return Ok(Value::Null);
        }
        return Ok(if list.iter().all(|n| *n == list[0]) { num(list[0]) } else { Value::Array(list.into_iter().map(num).collect()) });
    }
    let n = one(&v)?;
    Ok(if n == 0.0 { Value::Null } else { num(n) })
}
fn clean_per_word_map(m: Option<&Value>) -> Value {
    let mut out = Map::new();
    if let Some(Value::Object(src)) = m {
        for (k, v) in src {
            if plain_name(k, 100) {
                if let Ok(c) = clean_per_word(v) {
                    out.insert(k.clone(), c);
                }
            }
        }
    }
    Value::Object(out)
}

/// hot-experts.js cleanHotGB.
fn clean_hot_gb(v: Option<&Value>) -> Value {
    let n = number(v);
    if n.is_finite() && (1.0..=12.0).contains(&n) {
        num(js::round(n * 2.0) / 2.0)
    } else {
        Value::Null
    }
}

/// model-family.js cleanPresets (Qwen's sampling presets set by hand).
pub fn clean_presets(v: Option<&Value>) -> Value {
    let mut out = Map::new();
    out.insert("on".into(), Value::Bool(is_true(v.and_then(|x| get(x, "on")))));
    let fields: [(&str, f64, f64); 6] = [("temperature", 0.0, 2.0), ("top_p", 0.0, 1.0), ("top_k", 0.0, 200.0), ("min_p", 0.0, 1.0), ("presence_penalty", 0.0, 2.0), ("repeat_penalty", 1.0, 2.0)];
    for id in ["thinking", "coding", "quick"] {
        let Some(row) = v.and_then(|x| get(x, id)).filter(|r| matches!(r, Value::Object(_) | Value::Array(_))) else { continue };
        let mut r = Map::new();
        for (k, lo, hi) in fields {
            let raw = get(row, k);
            let n = number(raw);
            if raw.is_some_and(|x| !x.is_null() && x.as_str() != Some("")) && n.is_finite() {
                let x = if k == "top_k" { js::round(n) } else { n };
                r.insert(k.into(), num(x.max(lo).min(hi)));
            }
        }
        if !r.is_empty() {
            out.insert(id.into(), Value::Object(r));
        }
    }
    Value::Object(out)
}

/// self-work.js cleanSelfWork.
fn clean_self_work(v: Option<&Value>) -> Value {
    let o = v.filter(|x| matches!(x, Value::Object(_) | Value::Array(_))).cloned().unwrap_or(json!({}));
    let ctx = if js::num_in(get(&o, "ctx"), &[524288.0, 1048576.0]) { get(&o, "ctx").cloned().unwrap() } else { json!(524288) };
    let mut out = Map::new();
    out.insert("enabled".into(), Value::Bool(is_true(get(&o, "enabled"))));
    out.insert("ctx".into(), ctx);
    out.insert("repos".into(), Value::Array(clean_repos(get(&o, "repos"))));
    out.insert("helpers".into(), Value::Bool(is_true(get(&o, "helpers"))));
    if let Some(mdl) = get(&o, "model").and_then(Value::as_str).filter(|s| js::chars_ok(s, 1, 160, |c| word(c) || matches!(c, '.' | ':' | '/' | '@' | '+' | '-'))) {
        out.insert("model".into(), sv(mdl));
    }
    Value::Object(out)
}

/// self-work.js cleanRepos (sources: an https link with no password, or a full folder path).
pub fn clean_repos(list: Option<&Value>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen: Vec<String> = vec!["bob".into(), "patches".into()];
    for r in list.and_then(Value::as_array).cloned().unwrap_or_default() {
        let source = clean_source(&string_or(get(&r, "source")));
        if source.is_empty() {
            continue;
        }
        let raw = if truthy(get(&r, "name")) { string(get(&r, "name")) } else { name_from(&source) };
        let name = js::slice(trim(&js::squash_space(&raw.chars().filter(|c| !js::is_control(*c) && !"<>{}\"`\\".contains(*c)).collect::<String>())), 40);
        let id = repo_slug(&name);
        if name.is_empty() || id.is_empty() || seen.contains(&id) {
            continue;
        }
        seen.push(id.clone());
        out.push(json!({ "id": id, "name": name, "source": source }));
        if out.len() >= 20 {
            break;
        }
    }
    out
}
fn string_or(v: Option<&Value>) -> String {
    js::string_or_empty(v)
}
fn clean_source(v: &str) -> String {
    let t = trim(v);
    if t.is_empty() || js::len16(t) > 400 || js::has_control(t) {
        return String::new();
    }
    if t.len() >= 8 && t[..8].eq_ignore_ascii_case("https://") {
        // A link: no user name or password, no spaces. Written back the way the URL class does for a plain link.
        let rest = &t[8..];
        let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        if rest[..host_end].contains('@') || rest.chars().any(js::is_js_space) || host_end == 0 {
            return String::new();
        }
        let s = format!("https://{}{}", rest[..host_end].to_lowercase(), if host_end == rest.len() { "/" } else { &rest[host_end..] });
        return s.strip_suffix('/').unwrap_or(&s).to_string();
    }
    let drive = t.len() >= 3 && t.as_bytes()[0].is_ascii_alphabetic() && t.as_bytes()[1] == b':' && matches!(t.as_bytes()[2], b'\\' | b'/');
    if js::is_abs(t) || drive {
        t.to_string()
    } else {
        String::new()
    }
}
pub fn repo_slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    js::slice(out.trim_matches('-'), 40)
}
fn name_from(source: &str) -> String {
    let t = source.trim_end_matches(['/', '\\']);
    let last = t.rsplit(['/', '\\']).next().unwrap_or("");
    let n = if last.len() >= 4 && last[last.len() - 4..].eq_ignore_ascii_case(".git") { &last[..last.len() - 4] } else { last };
    if n.is_empty() {
        "repo".into()
    } else {
        n.to_string()
    }
}

/// engine-tuning.js cleanTuning.
pub fn clean_tuning(t: Option<&Value>) -> Value {
    let mode = js::str_in(t.and_then(|x| get(x, "mode")), &["bob", "hand", "conductor"]).unwrap_or("conductor");
    let mut brains = Map::new();
    let mut add = |mdl: Option<&Value>, v: &Value| {
        let Some(mdl) = mdl.and_then(Value::as_str).filter(|s| !s.is_empty() && js::len16(s) <= 300) else { return };
        let l = clean_levers(v);
        if !l.is_empty() {
            brains.insert(mdl.to_string(), Value::Object(l));
        }
    };
    if let Some(Value::Array(list)) = t.and_then(|x| get(x, "list")) {
        for row in list.iter().take(200) {
            add(get(row, "model"), row);
        }
    }
    if let Some(Value::Object(b)) = t.and_then(|x| get(x, "brains")) {
        for (k, v) in b {
            add(Some(&sv(k.as_str())), v);
        }
    }
    let mut out = Map::new();
    out.insert("mode".into(), sv(mode));
    out.insert("brains".into(), Value::Object(brains));
    for k in ["fitWindow", "readerOnDemand", "liveLayers", "guessDial"] {
        if is_true(t.and_then(|x| get(x, k))) {
            out.insert(k.into(), Value::Bool(true));
        }
    }
    Value::Object(out)
}
/// engine-tuning.js savedTuning.
pub(crate) fn saved_tuning(t: &Value) -> Value {
    let mut out = Map::new();
    out.insert("mode".into(), t["mode"].clone());
    for k in ["fitWindow", "readerOnDemand", "liveLayers", "guessDial"] {
        if is_true(get(t, k)) {
            out.insert(k.into(), Value::Bool(true));
        }
    }
    let list: Vec<Value> = t["brains"].as_object().map(|b| b.iter().map(|(mdl, l)| {
        let mut row = Map::new();
        row.insert("model".into(), sv(mdl.as_str()));
        row.extend(l.as_object().cloned().unwrap_or_default());
        Value::Object(row)
    }).collect()).unwrap_or_default();
    out.insert("list".into(), Value::Array(list));
    Value::Object(out)
}
pub(crate) fn clean_levers(v: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let Value::Object(src) = v else { return out };
    let fields = tables()["tuningFields"].as_array().cloned().unwrap_or_default();
    for (k, raw) in src {
        let Some(f) = fields.iter().find(|f| f["k"].as_str() == Some(k)) else { continue };
        if raw.is_null() || raw.as_str() == Some("") || raw.is_boolean() {
            continue;
        }
        let n = number(Some(raw));
        let (lo, hi) = (f["min"].as_f64().unwrap_or(0.0), f["max"].as_f64().unwrap_or(0.0));
        if !n.is_finite() || n < lo || n > hi || (f["int"] == json!(true) && n != n.trunc()) {
            continue;
        }
        out.insert(k.clone(), num(n));
    }
    out
}

/// job-helps.js cleanJobHelps.
pub fn clean_job_helps(v: Option<&Value>) -> Value {
    let src = v.filter(|x| x.is_object()).cloned().unwrap_or(json!({}));
    let t = &tables()["jobHelps"];
    let mut out = Map::new();
    for k in str_list(&t["keys"]) {
        out.insert(k.clone(), Value::Bool(is_true(get(&src, &k))));
    }
    let mins: Vec<f64> = t["minutes"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    let mn = number(get(&src, "minutes"));
    out.insert("minutes".into(), if mins.contains(&mn) { num(mn) } else { t["defaultMinutes"].clone() });
    let editors = str_list(&t["editors"]);
    let ed = get(&src, "editor").and_then(Value::as_str).filter(|e| editors.iter().any(|x| x == e)).unwrap_or("vscode");
    out.insert("editor".into(), sv(ed));
    Value::Object(out)
}

/// notes-folders.js cleanNotesFolders.
pub fn clean_notes_folders(v: Option<&Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for x in v.and_then(Value::as_array).cloned().unwrap_or_default() {
        let p = get(&x, "path").and_then(Value::as_str).map(trim).unwrap_or("").to_string();
        let drive = p.len() >= 3 && p.as_bytes()[0].is_ascii_alphabetic() && p.as_bytes()[1] == b':' && matches!(p.as_bytes()[2], b'\\' | b'/');
        if p.is_empty() || js::len16(&p) > 1024 || !(js::is_abs(&p) || drive) {
            continue;
        }
        if out.iter().any(|o| o["path"].as_str() == Some(&p)) {
            continue;
        }
        let kind = if get(&x, "kind").and_then(Value::as_str) == Some("onenote") { "onenote" } else { "obsidian" };
        out.push(json!({ "kind": kind, "path": p }));
    }
    out.truncate(10);
    out
}

/// config.js cleanVoiceMap.
fn clean_voice_map(m: Option<&Value>) -> Value {
    let mut out = Map::new();
    if let Some(Value::Object(src)) = m {
        for (k, v) in src.iter().take(30) {
            let cleaned: String = k.chars().filter(|c| !js::is_control(*c) && !"<>\"'`".contains(*c)).collect();
            let name = js::slice(trim(&cleaned), 40);
            let vs = string(Some(v));
            if !name.is_empty() && (v.as_str() == Some("auto") || kokoro_voice_like(&vs, 12)) {
                out.insert(name, sv(vs));
            }
        }
    }
    Value::Object(out)
}

/// agent-companies.js cleanChatHeads.
pub fn clean_chat_heads(v: Option<&Value>) -> Value {
    let mut out = Map::new();
    if let Some(o @ Value::Object(_)) = v {
        for id in str_list(&tables()["companies"]) {
            if is_true(get(o, &id)) {
                out.insert(id, Value::Bool(true));
            }
        }
    }
    Value::Object(out)
}

/// harness.js cleanHarness.
pub(crate) fn clean_harness(key: &str, v: Option<&Value>) -> Value {
    match key {
        // guestChat (Incognito chats) is on until switched off, unlike Bob's.
        "chatPlaces" | "guestChat" => Value::Bool(not_false(v)),
        "crashCatcher" | "safeStart" | "settingsUndo" | "weeklyReport" | "contextNoReload" | "quickFollowUps" | "tryFromHere" | "pinMessages" | "amnesiaOffer" => Value::Bool(is_true(v)),
        "quietHours" => {
            let q = v.filter(|x| truthy(Some(x)) && matches!(x, Value::Object(_) | Value::Array(_))).cloned().unwrap_or(json!({}));
            json!({ "on": is_true(get(&q, "on")), "from": clean_time(get(&q, "from"), "22:00"), "to": clean_time(get(&q, "to"), "07:00") })
        }
        "fadeChat" => {
            let f = v.filter(|x| truthy(Some(x)) && matches!(x, Value::Object(_) | Value::Array(_))).cloned().unwrap_or(json!({}));
            let n = js::round(number(get(&f, "minutes")));
            json!({ "on": is_true(get(&f, "on")), "minutes": if n.is_finite() { num(n.clamp(1.0, 525_600.0)) } else { json!(60) }, "mode": if get(&f, "mode").and_then(Value::as_str) == Some("delete") { "delete" } else { "hide" } })
        }
        "amnesiaMade" => sv(if v.and_then(Value::as_str) == Some("delete") { "delete" } else { "keep" }),
        "amnesiaAutoOff" => {
            let n = number(v);
            if [0.0, 60.0, 240.0, 1440.0].contains(&n) {
                num(n)
            } else {
                json!(0)
            }
        }
        "globalAsk" => {
            let g = v.filter(|x| truthy(Some(x)) && matches!(x, Value::Object(_) | Value::Array(_))).cloned().unwrap_or(json!({}));
            let keys = ["CommandOrControl+Shift+Space", "CommandOrControl+Space", "CommandOrControl+Alt+B", "Alt+Shift+B"];
            let k = js::str_in(get(&g, "key"), &keys).unwrap_or(keys[0]);
            json!({ "on": is_true(get(&g, "on")), "key": k })
        }
        _ => undef(),
    }
}
fn clean_time(v: Option<&Value>, d: &str) -> String {
    match v.and_then(Value::as_str).map(trim) {
        Some(t) if hhmm(t) => t.to_string(),
        _ => d.to_string(),
    }
}
/// `/^([01]\d|2[0-3]):[0-5]\d$/`.
pub fn hhmm(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 5 && b[2] == b':' && b.iter().enumerate().all(|(i, c)| i == 2 || c.is_ascii_digit()) && (b[0] < b'2' || (b[0] == b'2' && b[1] <= b'3')) && b[0] <= b'2' && b[3] <= b'5'
}

/// everyday.js cleanTextSize.
pub fn clean_text_size(v: Option<&Value>) -> Value {
    let n = js::round(number(v) / 10.0) * 10.0;
    if n.is_finite() {
        num(n.clamp(80.0, 160.0))
    } else {
        json!(100)
    }
}
/// everyday.js cleanPlace.
pub fn clean_place(v: Option<&Value>) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => string(x),
    };
    let kept: String = s.chars().filter(|c| js::letter_or_digit(*c) || matches!(c, ' ' | ',' | '.' | '\'' | '-')).collect();
    js::slice(trim(&js::squash_space(&kept)), 60)
}

/// One House style field: (key, kind, lowest, highest, choices).
type HouseField = (&'static str, &'static str, f64, f64, &'static [&'static str]);

/// public/house-style.js cleanHouseStyle.
pub fn clean_house_style(x: Option<&Value>) -> Value {
    let mut out = Map::new();
    let groups: [(&str, &[HouseField]); 5] = [
        ("music", &[("style", "text", 0.0, 0.0, &[]), ("seconds", "seconds", 10.0, 240.0, &[]), ("vocals", "choice", 0.0, 0.0, &["instrumental", "lyrics"])]),
        ("pictures", &[("style", "text", 0.0, 0.0, &[]), ("shape", "choice", 0.0, 0.0, &["square", "wide", "tall"])]),
        ("video", &[("style", "text", 0.0, 0.0, &[]), ("seconds", "seconds", 1.0, 5.0, &[])]),
        ("sfx", &[("seconds", "seconds", 1.0, 20.0, &[])]),
        ("times", &[("morning", "time", 0.0, 0.0, &[]), ("afternoon", "time", 0.0, 0.0, &[]), ("evening", "time", 0.0, 0.0, &[]), ("night", "time", 0.0, 0.0, &[])]),
    ];
    for (group, fields) in groups {
        let src = x.filter(|v| matches!(v, Value::Object(_) | Value::Array(_))).and_then(|v| get(v, group)).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
        let mut o = Map::new();
        for (k, kind, lo, hi, choices) in fields {
            let v = get(&src, k);
            match *kind {
                "text" => {
                    if let Some(s) = v.and_then(Value::as_str).filter(|s| !trim(s).is_empty()) {
                        let r: String = s.chars().map(|c| if "\r\n<>{}".contains(c) { ' ' } else { c }).collect();
                        o.insert(k.to_string(), sv(js::slice(trim(&js::squash_space(&r)), 80)));
                    }
                }
                "seconds" => {
                    if v.is_some_and(|x| !x.is_null() && x.as_str() != Some("")) && number(v).is_finite() {
                        o.insert(k.to_string(), num(js::round(number(v)).max(*lo).min(*hi)));
                    }
                }
                "choice" => {
                    if let Some(s) = js::str_in(v, choices) {
                        o.insert(k.to_string(), sv(s));
                    }
                }
                _ => {
                    if let Some(s) = v.and_then(Value::as_str).filter(|s| hhmm(s)) {
                        o.insert(k.to_string(), sv(s));
                    }
                }
            }
        }
        if !o.is_empty() {
            out.insert(group.into(), Value::Object(o));
        }
    }
    Value::Object(out)
}

/// config.js cleanProjects.
pub(crate) fn clean_projects(list: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(list)) = list else { return vec![] };
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for p in list.iter().take(50) {
        let raw = js::string_or_empty(get(p, "name"));
        let name = js::slice(trim(&js::squash_space(&raw.chars().filter(|c| !js::is_control(*c) && !"<>{}\"`\\".contains(*c)).collect::<String>())), 60);
        let dir_raw = js::string_or_empty(get(p, "path"));
        let dir = trim(&dir_raw.chars().filter(|c| !js::is_control(*c)).collect::<String>()).to_string();
        if name.is_empty() || dir.is_empty() || !js::is_abs(&dir) || seen.contains(&name.to_lowercase()) {
            continue;
        }
        seen.push(name.to_lowercase());
        out.push(json!({ "name": name, "path": dir }));
    }
    out
}

/// config.js cleanDir.
pub fn clean_dir(d: Option<&Value>) -> String {
    let s = d.and_then(Value::as_str).map(|s| trim(&s.chars().filter(|c| !js::is_control(*c)).collect::<String>()).to_string()).unwrap_or_default();
    if !s.is_empty() && js::is_abs(&s) && js::len16(&s) < 260 {
        ps(&js::resolve(Path::new(&s)))
    } else {
        String::new()
    }
}

/// hk-settings.js cleanHousekeeping.
pub fn clean_housekeeping(v: &Value) -> Value {
    let chosen = is_true(get(v, "chosen"));
    let mut out = Map::new();
    out.insert("enabled".into(), Value::Bool(if chosen { is_true(get(v, "enabled")) } else { true }));
    out.insert("wakeBrain".into(), Value::Bool(is_true(get(v, "wakeBrain"))));
    if chosen {
        out.insert("chosen".into(), Value::Bool(true));
    }
    let mut seen: Vec<String> = Vec::new();
    let mut folders = Vec::new();
    for f in js::concat_list(get(v, "extraFolders")) {
        let c = clean_folder(&f);
        if c.is_empty() || seen.contains(&c.to_lowercase()) {
            continue;
        }
        seen.push(c.to_lowercase());
        folders.push(sv(c));
    }
    folders.truncate(20);
    out.insert("extraFolders".into(), Value::Array(folders));
    if let Some(e) = get(v, "embedModel").and_then(Value::as_str).filter(|s| plain_name(s, 80)) {
        out.insert("embedModel".into(), sv(e));
    }
    let units = str_list(&tables()["units"]);
    if let Some(kinds) = tables()["housekeeping"].as_object() {
        for (k, kd) in kinds {
            let c = js::or(get(v, k), &Value::Null);
            let n = js::round(number(get(c, "n")));
            let unit = get(c, "unit").and_then(Value::as_str).filter(|u| units.iter().any(|x| x == u)).map(sv).unwrap_or_else(|| kd["def"]["unit"].clone());
            let auto = get(c, "mode").and_then(Value::as_str) == Some("auto") && kd.get("askOnly") != Some(&Value::Bool(true));
            out.insert(k.clone(), json!({ "n": if (1.0..=999.0).contains(&n) { num(n) } else { kd["def"]["n"].clone() }, "unit": unit, "mode": if auto { "auto" } else { "ask" } }));
        }
    }
    Value::Object(out)
}
/// hk-settings.js cleanFolder.
pub(crate) fn clean_folder(f: &Value) -> String {
    let Some(f) = f.as_str() else { return String::new() };
    let mut s = trim(f).to_string();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].to_string();
    }
    let s = s.trim_end_matches(['\\', '/']).to_string();
    if s.is_empty() || js::len16(&s) > 400 || s.contains(['\0', '\n', '\r']) {
        return String::new();
    }
    let b = s.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    if !(drive || s.starts_with('/')) {
        return String::new();
    }
    s
}

/// checkin-settings.js cleanCheckins.
pub(crate) fn clean_checkins(v: &Value) -> Value {
    let at_raw = js::string_or_empty(get(v, "at"));
    let at_t = trim(&at_raw);
    let at = at_t
        .split_once(':')
        .filter(|(h, mm)| (1..=2).contains(&h.len()) && h.bytes().all(|c| c.is_ascii_digit()) && mm.len() == 2 && mm.bytes().all(|c| c.is_ascii_digit()))
        .filter(|(h, mm)| h.parse::<u32>().unwrap_or(99) <= 23 && mm.parse::<u32>().unwrap_or(99) <= 59)
        .map(|(h, mm)| format!("{h:0>2}:{mm}"))
        .unwrap_or_else(|| "09:00".into());
    let hours = js::round(number(get(v, "hours")));
    let mut checks = Map::new();
    for k in ["downloads", "tasks", "schedules", "disk"] {
        checks.insert(k.into(), Value::Bool(not_false(get(v, "checks").and_then(|c| get(c, k)))));
    }
    let own: Vec<Value> = js::concat_list(get(v, "own")).iter().map(|l| js::slice(trim(&js::squash_space(&if l.is_null() { String::new() } else { string(Some(l)) })), 160)).filter(|s| !s.is_empty()).take(8).map(sv).collect();
    json!({ "enabled": is_true(get(v, "enabled")), "how": js::str_in(get(v, "how"), &["daily", "weekdays", "hours"]).unwrap_or("daily"), "at": at, "hours": if (1.0..=24.0).contains(&hours) { num(hours) } else { json!(4) }, "checks": checks, "own": own })
}

fn clean_adventure(a: &Value) -> Value {
    let x = js::or(get(a, "extras"), &Value::Null);
    let mut extras = Map::new();
    for k in ["dice", "sounds", "voice", "pictures", "scenePics", "portraits", "music"] {
        extras.insert(k.into(), Value::Bool(is_true(get(x, k))));
    }
    if extras["pictures"] != Value::Bool(true) {
        extras.insert("scenePics".into(), Value::Bool(false));
    }
    let r = js::or(get(a, "rules"), &Value::Null);
    let mut rules = Map::new();
    for k in ["map", "coins", "breath", "secrets", "riddles", "badges"] {
        rules.insert(k.into(), Value::Bool(is_true(get(r, k))));
    }
    json!({
        "gm": if get(a, "gm").and_then(Value::as_str) == Some("main") { "main" } else { "biggest" },
        "players": if get(a, "players").and_then(Value::as_str) == Some("gm") { "gm" } else { "own" },
        "extras": extras, "rules": rules,
        "difficulty": js::str_in(get(a, "difficulty"), &["easy", "hard"]).unwrap_or("normal")
    })
}

/// hands-settings.js cleanHands.
pub fn clean_hands(v: &Value) -> Value {
    let mut out = Map::new();
    for k in ["enabled", "held", "free", "today"] {
        out.insert(k.into(), Value::Bool(is_true(get(v, k))));
    }
    for id in str_list(&tables()["hands"]) {
        out.insert(id.clone(), json!({ "on": is_true(get(v, &id).and_then(|h| get(h, "on"))) }));
    }
    let paths = |key: &str| -> Value {
        let list: Vec<Value> = js::concat_list(get(v, key)).iter().map(clean_path).filter(|p| p.as_str().is_some_and(hands_abs)).collect();
        Value::Array(unique(list).into_iter().take(30).collect())
    };
    out.insert("folders".into(), paths("folders"));
    out.insert("sortRules".into(), clean_sort_rules(get(v, "sortRules")));
    out.insert("readOnlyFolders".into(), paths("readOnlyFolders"));
    let mut limits = Map::new();
    for k in str_list(&tables()["limits"]) {
        limits.insert(k.clone(), Value::Bool(not_false(get(v, "limits").and_then(|l| get(l, &k)))));
    }
    out.insert("limits".into(), Value::Object(limits));
    let t = number(get(v, "timeoutMin"));
    out.insert("timeoutMin".into(), if [1.0, 5.0, 15.0, 30.0, 60.0, 120.0].contains(&t) { num(t) } else { json!(15) });
    out.insert("strictOffline".into(), Value::Bool(is_true(get(v, "strictOffline"))));
    out.insert("eyesCheck".into(), Value::Bool(not_false(get(v, "eyesCheck"))));
    Value::Object(out)
}
fn hands_abs(p: &str) -> bool {
    let b = p.as_bytes();
    js::len16(p) < 400 && !p.contains('\0') && ((b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')) || p.starts_with('/'))
}
/// clean-path.js cleanPath.
pub(crate) fn clean_path(v: &Value) -> Value {
    let Some(s) = v.as_str() else { return v.clone() };
    let invisible = |c: char| matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{AD}');
    let t: String = s.chars().filter(|c| !invisible(*c)).map(|c| if c == '\u{a0}' { ' ' } else { c }).collect();
    let mut t = trim(&t).to_string();
    for _ in 0..3 {
        let cs: Vec<char> = t.chars().collect();
        if cs.len() < 2 {
            break;
        }
        let (a, z) = (cs[0], cs[cs.len() - 1]);
        let same = "\"'“”‘’`".contains(a) && a == z;
        let curly = "“‘".contains(a) && "”’".contains(z);
        if !(same || curly) {
            break;
        }
        t = trim(&cs[1..cs.len() - 1].iter().collect::<String>()).to_string();
    }
    sv(t)
}
fn clean_sort_rules(v: Option<&Value>) -> Value {
    let defaults = tables()["sortRules"].clone();
    let Some(Value::Array(list)) = v.filter(|x| x.as_array().is_some_and(|a| !a.is_empty())) else { return defaults };
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for r in list.iter().take(20) {
        if !matches!(r, Value::Object(_) | Value::Array(_)) {
            continue;
        }
        let raw = js::string_or_empty(get(r, "id")).to_lowercase();
        let mut id = js::slice(&raw.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-').collect::<String>(), 30);
        if id.is_empty() {
            id = format!("rule{}", out.len() + 1);
        }
        while seen.contains(&id) {
            id.push('x');
        }
        seen.push(id.clone());
        let exts: Vec<Value> = unique(js::concat_list(get(r, "exts")).iter().map(|e| {
            let s = trim(&js::string_or_empty(Some(e))).to_lowercase();
            let s = s.strip_prefix('*').unwrap_or(&s);
            let s = format!(".{}", s.strip_prefix('.').unwrap_or(s));
            if (2..=11).contains(&s.len()) && s[1..].bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) { s } else { String::new() }
        }).filter(|s| !s.is_empty()).map(sv).collect()).into_iter().take(40).collect();
        let label = js::slice(trim(&(if truthy(get(r, "label")) { string(get(r, "label")) } else { "Files".into() }).replace(['\r', '\n'], " ")), 60);
        let pattern = js::slice(trim(&js::string_or_empty(get(r, "pattern")).replace(['\r', '\n'], "")), 200);
        let dest = get(r, "dest").and_then(Value::as_str).filter(|d| hands_abs(d)).unwrap_or("");
        out.push(json!({ "id": id, "label": if label.is_empty() { "Files".to_string() } else { label }, "on": not_false(get(r, "on")), "exts": exts, "when": js::str_in(get(r, "when"), &["episode", "notEpisode"]).unwrap_or(""), "pattern": pattern, "dest": dest }));
    }
    Value::Array(out)
}

/// config.js cleanStyle.
pub fn clean_style(st: Option<&Value>) -> Value {
    let mut out = Map::new();
    let Some(st) = st.filter(|s| matches!(s, Value::Object(_) | Value::Array(_))) else { return Value::Object(out) };
    let theme_id = |s: &str| js::chars_ok(s, 2, 40, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if let Some(t) = get(st, "theme").and_then(Value::as_str).filter(|t| theme_id(t)) {
        out.insert("theme".into(), sv(old_theme(t).unwrap_or(t)));
    }
    if let Some(mo) = js::str_in(get(st, "motion"), &["on", "system", "off"]) {
        out.insert("motion".into(), sv(mo));
    }
    if let Some(b) = get(st, "openNowOnNeed").filter(|b| b.is_boolean()) {
        out.insert("openNowOnNeed".into(), b.clone());
    }
    if let Some(a) = js::str_in(get(st, "avatar"), &["pixel", "cube"]) {
        out.insert("avatar".into(), sv(a));
    }
    if is_true(get(st, "avatarKept")) {
        out.insert("avatarKept".into(), Value::Bool(true));
    }
    if let Some(l) = js::str_in(get(st, "look"), &["classic", "lamplight", "terminal"]) {
        out.insert("look".into(), sv(l));
    }
    if is_true(get(st, "lampMoved")) {
        out.insert("lampMoved".into(), Value::Bool(true));
    }
    if let Some(l) = js::str_in(get(st, "lamp"), &["mercury", "sodium", "thallium", "neon"]) {
        out.insert("lamp".into(), sv(l));
    }
    if let Some(Value::Array(custom)) = get(st, "custom") {
        let keys = ["bg", "panel", "card", "you", "line", "text", "muted", "accent", "onAccent", "good", "warn", "bad", "spriteBg"];
        let list: Vec<Value> = custom.iter().take(24).filter(|t| {
            let id = string(get(t, "id"));
            matches!(t, Value::Object(_) | Value::Array(_)) && theme_id(&id) && id.starts_with("my-")
        }).map(|t| {
            let mut colors = Map::new();
            for k in keys {
                let c = js::string_or_empty(get(t, "colors").and_then(|c| get(c, k)));
                if c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
                    colors.insert(k.into(), sv(c.to_lowercase()));
                }
            }
            let name = get(t, "name").and_then(Value::as_str).map(trim).filter(|n| js::chars_ok(n, 1, 30, |c| js::letter_or_digit(c) || "' .&()!-".contains(c))).unwrap_or("My theme");
            let mut th = Map::new();
            th.insert("id".into(), sv(string(get(t, "id"))));
            th.insert("name".into(), sv(name));
            th.insert("group".into(), sv("Yours"));
            th.insert("colors".into(), Value::Object(colors));
            if let Some(f) = js::str_in(get(t, "font"), &["system", "plex", "mono", "serif", "rounded"]) {
                th.insert("font".into(), sv(f));
            }
            if let Some(r) = get(t, "radius").and_then(Value::as_f64).filter(|r| r.is_finite()) {
                th.insert("radius".into(), num(js::round(r).clamp(0.0, 20.0)));
            }
            for f in ["blueprint", "outlined", "flat"] {
                if is_true(get(t, f)) {
                    th.insert(f.into(), Value::Bool(true));
                }
            }
            Value::Object(th)
        }).collect();
        out.insert("custom".into(), Value::Array(list));
    }
    Value::Object(out)
}

/// no-internet.js noInternetOf (for the saved value).
pub(crate) fn no_internet_of(v: Option<&Value>) -> Value {
    let v = js::or(v, &Value::Null);
    let allow: Vec<Value> = unique(js::concat_list(get(v, "allow").filter(|a| a.is_array())).iter().map(|s| clean_site(&js::string_or_empty(Some(s)))).filter(|s| !s.is_empty()).map(sv).collect()).into_iter().take(200).collect();
    json!({ "on": is_true(get(v, "on")), "home": not_false(get(v, "home")), "bobNet": not_false(get(v, "bobNet")), "allow": allow })
}
fn clean_site(s: &str) -> String {
    let mut h = trim(s).to_lowercase();
    if h.is_empty() {
        return h;
    }
    if let Some(i) = h.find("://") {
        let scheme = &h[..i];
        if scheme.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && scheme.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+.-".contains(c)) {
            h = h[i + 3..].to_string();
        }
    }
    if let Some(i) = h.find(['/', '?', '#']) {
        h.truncate(i);
    }
    if let Some(x) = h.strip_prefix("*.") {
        h = x.to_string();
    }
    if let Some(x) = h.strip_suffix('.') {
        h = x.to_string();
    }
    if h.starts_with('[') {
        if let Some(e) = h.find(']').filter(|e| *e > 1) {
            h = h[1..e].to_string();
        }
    } else if h.matches(':').count() == 1 {
        if let Some((a, b)) = h.rsplit_once(':') {
            if !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()) {
                h = a.to_string();
            }
        }
    }
    let name = js::chars_ok(&h, 1, 253, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-');
    let addr = js::chars_ok(&h, 2, 45, |c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    if name || addr {
        h
    } else {
        String::new()
    }
}
pub(crate) fn clean_private_web(x: Option<&Value>) -> Value {
    let o = x.filter(|v| v.is_object()).cloned().unwrap_or(json!({}));
    let route = get(&o, "route").and_then(Value::as_str).map(trim).filter(|r| route_ok(r)).map(|r| r.strip_suffix('/').unwrap_or(r).to_string()).unwrap_or_default();
    json!({ "on": is_true(get(&o, "on")), "route": route, "otherSources": not_false(get(&o, "otherSources")), "humanCheck": is_true(get(&o, "humanCheck")) })
}
/// private-web.js ROUTE_RX.
pub(crate) fn route_ok(r: &str) -> bool {
    let Some((scheme, rest)) = r.split_once("://") else { return false };
    if !["socks5h", "socks5", "socks4", "http", "https"].contains(&scheme.to_lowercase().as_str()) {
        return false;
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (host, port) = if rest.starts_with('[') {
        let Some(e) = rest.find(']') else { return false };
        let inner = &rest[1..e];
        if inner.is_empty() || !inner.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
            return false;
        }
        ("x", &rest[e + 1..])
    } else {
        let e = rest.find(':').unwrap_or(rest.len());
        (&rest[..e], &rest[e..])
    };
    let host_ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let port_ok = port.is_empty() || port.strip_prefix(':').is_some_and(|p| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    host_ok && port_ok
}
fn clean_search_backup(x: Option<&Value>) -> Value {
    let o = x.filter(|v| v.is_object()).cloned().unwrap_or(json!({}));
    let order_all = ["marginalia", "brave", "mojeek", "tavily", "firecrawl"];
    let mut use_ = Map::new();
    for k in order_all {
        use_.insert(k.into(), Value::Bool(is_true(get(&o, "use").and_then(|u| get(u, k)))));
    }
    let mut order: Vec<Value> = unique(js::concat_list(get(&o, "order")).into_iter().filter(|k| js::str_in(Some(k), &order_all).is_some()).collect());
    for k in order_all {
        if !order.iter().any(|x| x == k) {
            order.push(sv(k));
        }
    }
    let mut caps = Map::new();
    for k in order_all {
        let n = js::round(number(get(&o, "caps").and_then(|c| get(c, k))));
        caps.insert(k.into(), if n.is_finite() && n >= 0.0 { num(n.min(100_000.0)) } else { tables()["searchFree"][k].clone() });
    }
    json!({ "use": use_, "order": order, "caps": caps })
}
pub fn clean_backup(b: Option<&Value>) -> Value {
    let v = b.filter(|x| matches!(x, Value::Object(_) | Value::Array(_))).cloned().unwrap_or(json!({}));
    let raw = js::string_or_empty(get(&v, "folder"));
    let folder = js::slice(trim(&raw.chars().filter(|c| !js::is_control(*c)).collect::<String>()), 500);
    let drive = folder.len() >= 3 && folder.as_bytes()[0].is_ascii_alphabetic() && folder.as_bytes()[1] == b':' && matches!(folder.as_bytes()[2], b'\\' | b'/');
    let keep = number(get(&v, "keep"));
    json!({
        "auto": is_true(get(&v, "auto")),
        "every": if get(&v, "every").and_then(Value::as_str) == Some("day") { "day" } else { "week" },
        "folder": if !folder.is_empty() && (js::is_abs(&folder) || drive) { folder } else { String::new() },
        "keep": if keep == keep.trunc() && (1.0..=30.0).contains(&keep) { num(keep) } else { json!(5) }
    })
}

/// own-models.js cleanOwnModels.
pub fn clean_own_models(list: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(list)) = list else { return vec![] };
    let gguf_path = |v: Option<&Value>| -> String {
        let s: String = js::string_or_empty(v).chars().filter(|c| !js::is_control(*c)).collect();
        let s = trim(&s).to_string();
        if !s.is_empty() && js::is_abs(&s) && s.to_lowercase().ends_with(".gguf") {
            s
        } else {
            String::new()
        }
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for o in list.iter().take(40) {
        let gguf = gguf_path(get(o, "gguf"));
        let id_raw = js::string_or_empty(get(o, "id"));
        let id_ok = id_raw.strip_prefix("own-").is_some_and(|r| {
            let mut c = r.chars();
            c.next().is_some_and(|f| f.is_ascii_lowercase() || f.is_ascii_digit()) && r.len() <= 41 && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '-')
        });
        if gguf.is_empty() || !id_ok || seen.contains(&id_raw) || seen.contains(&gguf.to_lowercase()) {
            continue;
        }
        seen.push(id_raw.clone());
        seen.push(gguf.to_lowercase());
        let mmproj = gguf_path(get(o, "mmproj"));
        let nraw: String = js::string_or_empty(get(o, "name")).chars().filter(|c| !js::is_control(*c) && !"<>{}\"`\\".contains(*c)).collect();
        let mut name = js::slice(trim(&js::squash_space(&nraw)), 60);
        if name.is_empty() {
            name = Path::new(&gguf).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let mut e = Map::new();
        e.insert("id".into(), get(o, "id").cloned().unwrap_or(Value::Null));
        e.insert("name".into(), sv(name));
        e.insert("gguf".into(), sv(gguf));
        if !mmproj.is_empty() {
            e.insert("mmproj".into(), sv(mmproj));
        }
        out.push(Value::Object(e));
    }
    out
}

/// catalog-added.js cleanAdded: model pages the owner added, shaped like catalogue entries.
pub fn clean_added(list: Option<&Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let txt = |v: Option<&Value>, n: usize| -> String {
        match v.and_then(Value::as_str) {
            Some(s) => js::slice(trim(&js::squash_space(&s.chars().filter(|c| !js::is_control(*c) && !"<>{}`\\".contains(*c)).collect::<String>())), n),
            None => String::new(),
        }
    };
    for e in js::concat_list(list) {
        let id = get(&e, "id").and_then(Value::as_str).unwrap_or("").to_string();
        let id_ok = id.strip_prefix("added-").is_some_and(|r| js::chars_ok(r, 3, 104, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-'));
        if !e.is_object() || !id_ok || seen.contains(&id) || out.len() >= 60 {
            continue;
        }
        let files: Vec<Value> = js::concat_list(get(&e, "files"))
            .into_iter()
            .take(2)
            .filter(|f| {
                let url = get(f, "url").and_then(Value::as_str).unwrap_or("");
                truthy(Some(f)) && added_url_ok(url) && !url.contains("..") && js::str_in(get(f, "role"), &["gguf", "mmproj"]).is_some() && js::int_of(get(f, "bytes")).is_some_and(|b| b > 0.0) && get(f, "sha256").and_then(Value::as_str).is_some_and(|s| hex(s, 64))
            })
            .map(|f| {
                let mut o = json!({ "url": f["url"], "role": f["role"], "verify": true, "bytes": f["bytes"], "sha256": f["sha256"] });
                if f["role"] == "mmproj" {
                    o["saveAs"] = sv(format!("{id}-mmproj.gguf"));
                }
                o
            })
            .collect();
        if files.is_empty() || files[0]["role"] != "gguf" || txt(get(&e, "name"), 80).is_empty() {
            continue;
        }
        let src = js::or(get(&e, "source"), &Value::Null).clone();
        let repo = js::string_or_empty(get(&src, "repo"));
        let commit = js::string_or_empty(get(&src, "commit"));
        let repo_ok = repo.split_once('/').is_some_and(|(a, b)| [a, b].iter().all(|p| !p.is_empty() && p.chars().all(|c| word(c) || c == '.' || c == '-')));
        if !repo_ok || !hex(&commit, 40) {
            continue;
        }
        let host = if files[0]["url"].as_str().unwrap_or("").to_lowercase().starts_with("https://modelscope.cn/") { "ms" } else { "hf" };
        let size = js::round(number(files[0].get("bytes")) / 1e9 * 10.0) / 10.0;
        seen.push(id.clone());
        let mut jobs = vec![];
        if size <= 6.0 {
            jobs.push("small");
        }
        jobs.extend(["bob", "deep", "tinker", "reviewer", "office"]);
        let site = if host == "ms" { "ModelScope" } else { "Hugging Face" };
        let mut entry = json!({
            "id": id, "family": "Added by you", "category": "chat", "jobs": jobs, "name": txt(get(&e, "name"), 80), "quant": txt(get(&e, "quant"), 20),
            "what": format!("Added by you from {repo} on {site}. Not one I've tried, so I don't recommend it over the brains I know."),
            "sizeGB": num(size), "vramGB": num((size + 1.0).ceil()), "license": txt(get(&e, "license"), 60), "trial": true, "added": true,
            "source": { "host": host, "repo": repo, "commit": commit }, "files": files
        });
        let low = repo.to_lowercase();
        let naughty = ["abliterat", "heretic", "uncensored", "derestrict", "decensor"].iter().any(|w| low.contains(w)) || ["norefus", "no-refus", "no_refus", "no refus"].iter().any(|w| low.contains(w));
        if naughty {
            entry["naughty"] = Value::Bool(true);
            entry["community"] = json!({ "by": repo.split('/').next().unwrap_or(""), "kind": "uncensored" });
        }
        out.push(entry);
    }
    out
}
/// catalog-added.js URL_OK.
fn added_url_ok(u: &str) -> bool {
    if crate::model_safety::blocked_uploader(u) {
        return false;
    }
    let low = u.to_lowercase();
    let rest = if let Some(r) = low.strip_prefix("https://huggingface.co/") {
        r
    } else if let Some(r) = low.strip_prefix("https://modelscope.cn/models/") {
        r
    } else {
        return false;
    };
    let parts: Vec<&str> = rest.splitn(5, '/').collect();
    if parts.len() != 5 {
        return false;
    }
    let seg = |s: &str| !s.is_empty() && s.chars().all(|c| word(c) || c == '.' || c == '-');
    seg(parts[0]) && seg(parts[1]) && parts[2] == "resolve" && parts[3].len() == 40 && parts[3].bytes().all(|b| b.is_ascii_hexdigit()) && parts[4].ends_with(".gguf") && parts[4].len() > 5 && parts[4].chars().all(|c| word(c) || ".%+/-".contains(c))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reviewer_address_is_tidied_as_bob_does() {
        assert_eq!(clean_review_server(Some(&json!({ "url": "laptop:8091", "model": "inkling", "name": "" }))), json!({ "url": "http://laptop:8091/v1", "model": "inkling", "name": "my review computer" }));
        assert_eq!(clean_review_server(Some(&json!({ "url": "http://pc/v2/", "name": "The <b>PC</b>" })))["url"], "http://pc/v2");
        assert_eq!(clean_review_server(Some(&json!({ "url": "http://pc/v2/", "name": "The <b>PC</b>" })))["name"], "The bPC/b");
        assert_eq!(clean_review_server(Some(&json!({ "url": "ftp://pc" }))), Value::Null);
        assert_eq!(clean_review_server(Some(&json!({ "url": "  " }))), Value::Null);
        assert_eq!(clean_review_server(Some(&json!("http://pc"))), Value::Null);
    }

    #[test]
    fn extra_write_roots_are_full_paths_only() {
        let d = std::env::temp_dir();
        let v = serde_json::json!([d.display().to_string(), "relative/x", 5, "", d.join("..").join(d.file_name().unwrap()).display().to_string()]);
        let got = super::clean_extra_write_roots(Some(&v));
        assert_eq!(got.as_array().unwrap().len(), 1, "{got}");
    }

    #[test]
    fn a_mac_counts_free_inactive_speculative_and_purgeable_pages() {
        let t = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               10.\nPages active:                            999.\nPages inactive:                             20.\nPages speculative:                           3.\nPages purgeable:                             1.\n";
        assert_eq!(vm_stat_free(t), 34 * 16384);
        assert_eq!(vm_stat_free("Pages free: 2."), 2 * 16384);
        assert_eq!(vm_stat_free(""), 0);
    }

    use super::*;

    fn home_at(dir: &Path) -> Home {
        Home::new(dir.join("config.json"), Some(dir.join("home")), &Value::Null)
    }
    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ls-config-{tag}-{}-{}", std::process::id(), js::now_ms()));
        std::fs::create_dir_all(p.join("home/inn/bob")).unwrap();
        p
    }

    #[test]
    fn the_card_found_at_start_counts_unless_a_size_is_set() {
        let d = temp("card");
        let with = |file: Value, gpu: Value| {
            std::fs::write(d.join("config.json"), file.to_string()).unwrap();
            let cfg = load(&home_at(&d), &Machine { gpu: Some(gpu), ..Machine::test() });
            crate::engine::extras::card_gb(&cfg)
        };
        assert_eq!(with(json!({}), json!({ "name": "A card", "vramGB": 16 })), 16.0);
        assert_eq!(with(json!({ "gpuVramGB": 12 }), json!({ "name": "A card", "vramGB": 16 })), 12.0);
        assert_eq!(with(json!({}), json!({ "name": "Built in", "vramGB": 8, "integrated": true })), 0.0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_wrong_kind_goes_back_to_its_default_and_defaults_apply_once() {
        let (kept, fixed) = check_settings(&json!({ "style": {}, "llamacpp": { "ctx": 1 } }), &json!({ "style": "dark", "llamacpp": { "ctx": "big", "threads": 4 }, "tray": "yes" }), "");
        assert_eq!(fixed, vec!["style", "llamacpp.ctx"]);
        assert_eq!(Value::Object(kept.clone()), json!({ "llamacpp": { "threads": 4 }, "tray": "yes" }));
        let mut k = json!({ "lookIcon": true, "defaultsSeen": ["scut-400"] }).as_object().unwrap().clone();
        assert_eq!(new_defaults(&mut k), vec!["tesseract-icon", "stock-qwen-brains", "native-hearing"]);
        assert!(!k.contains_key("lookIcon"));
        assert!(new_defaults(&mut k).is_empty());
    }

    #[test]
    fn moondust_moves_to_the_mercury_lamp_once() {
        assert_eq!(lamp_move(Some(&json!({ "theme": "slate" }))), Some(json!({ "theme": "mercury", "lamp": "mercury", "lampMoved": true })));
        assert_eq!(lamp_move(Some(&json!({ "theme": "nightside" }))), Some(json!({ "theme": "nightside", "lampMoved": true })));
        assert_eq!(lamp_move(Some(&json!({ "lampMoved": true }))), None);
    }

    #[test]
    fn settings_load_without_writing_and_without_secrets() {
        let dir = temp("load");
        std::fs::write(dir.join("config.json"), r#"{ "engine": "ollama", "remote": { "passcode": "1234" }, "llamacpp": { "ctx": 131072 } }"#).unwrap();
        std::fs::write(dir.join("home/inn/bob/settings.json"), r#"{ "catName": "Rex", "ollamaKeepAlive": "never", "callMe": "Sam", "tray": false }"#).unwrap();
        let before = std::fs::read(dir.join("home/inn/bob/settings.json")).unwrap();
        let cfg = load(&home_at(&dir), &Machine::test());
        assert_eq!(std::fs::read(dir.join("home/inn/bob/settings.json")).unwrap(), before);
        assert_eq!(cfg["catName"], "Rex");
        assert!(cfg.get("ollamaKeepAlive").is_none());
        assert_eq!((cfg["userName"].as_str(), cfg["windowsName"].as_str()), (Some("Sam"), Some("Tester")));
        assert_eq!(cfg["engine"], "ollama"); // written by hand in config.json, so it stays
        assert!(cfg["remote"].get("passcode").is_none());
        assert_eq!(cfg["llamacpp"]["legacyCtx"], 131072);
        assert_eq!(cfg["style"]["lampMoved"], true);
        assert!(cfg.get("stt").is_none()); // Hearing you stays with Ollama while Ollama is the engine
        assert_eq!(cfg["timeZone"], "UTC");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn per_word_counts_clean_as_node_does() {
        assert_eq!(clean_per_word(&json!("6, 6,4")).unwrap(), json!([6, 6, 4]));
        assert_eq!(clean_per_word(&json!("8")).unwrap(), json!(8));
        assert_eq!(clean_per_word(&json!([0, 0])).unwrap(), Value::Null);
        assert!(clean_per_word(&json!("x")).is_err());
    }

    #[test]
    fn small_checks_match_their_patterns() {
        assert!(hhmm("23:59") && !hhmm("24:00") && !hhmm("9:00"));
        assert_eq!(bob_file("C:\\m\\35Bob-Coder-Q3_K.gguf"), Some(("35".into(), "Q3".into())));
        assert_eq!(clean_site("https://Www.Example.com:8443/x"), "www.example.com");
        assert!(route_ok("socks5h://127.0.0.1:9050") && !route_ok("ftp://x"));
        assert!(arg_ok("-fa") && arg_ok("q8_0") && !arg_ok("/etc/passwd"));
    }
}
