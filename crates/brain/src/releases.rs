// GET /api/engines/latest?id=<engine>: "Get newer build" (models.js engineLatest, engines.js latestEngine): which
// build of an engine is installed here against the newest release with a build for this computer (asked live from
// GitHub through `Outside`), whether it is newer, and whether the same release was rebuilt.
//
// Where each engine comes from (its GitHub project, a pinned release, the build patterns for a graphics card and for
// the rest) is generated from Bob's engines.js into data/engine-releases.json (tools/engine-releases.mjs).
//
// Differences from Node, on purpose: the GitHub call has a connect timeout only (Node allows it 30 seconds in all),
// and BOB_BUNDLE_TOKEN (Bob's release builds only) is read from the Machine's environment keys.

use crate::config::Machine;
use crate::js::{self, get, truthy};
use crate::outside::Outside;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::OnceLock;

fn table() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../data/engine-releases.json")).expect("engine-releases.json is valid"))
}

/// engineFor's key for this computer: win-x64, mac-arm64, mac-x64, linux-x64 or linux-arm64.
fn computer_key(m: &Machine) -> String {
    let arch = if m.arch == "arm64" { "arm64" } else { "x64" };
    let arch = if m.os() == "win" { "x64" } else { arch };
    format!("{}-{arch}", m.os())
}

/// engines.js brainEnginePin: the Brain Engine build this Bob names for this computer (its release and the file's
/// checksum), on Windows and x64 Linux only.
pub fn brain_engine_pin(m: &Machine) -> Option<(String, String)> {
    brain_engine_pin_for(if m.platform == "win32" { "win-x64" } else if m.platform == "linux" && m.arch == "x64" { "linux-x64" } else { "" })
}

/// The same for another computer, such as a rented one ("linux-x64", "win-x64").
pub(crate) fn brain_engine_pin_for(key: &str) -> Option<(String, String)> {
    let pins = &table()["brainEnginePin"];
    let tag = pins.get("tag").filter(|t| truthy(Some(t)))?;
    let print = pins.get(key).filter(|p| !key.is_empty() && truthy(Some(p)))?;
    Some((js::string(Some(tag)), js::string(Some(print))))
}

/// engines.js TESTED_LLAMA: the llama.cpp build this Bob was tested with (package.json bob.bundledLlamaTag).
pub fn tested_llama() -> String {
    js::string(table().get("testedLlama"))
}

/// What Bob's installers and set-ups download, pinned (engine-releases.json "setups"): LibreOffice, OpenSCAD per
/// computer, the audio workshop's packages and Bob's own Python, the 3D workshop's packages, commit and add-ons.
pub fn setup_pins() -> Value {
    table()["setups"].clone()
}

/// The engine as this computer sees it, or None when Bob has no engine by that id.
pub fn engine_for(m: &Machine, id: &str) -> Option<Value> {
    table()["computers"][computer_key(m)].as_array()?.iter().find(|e| e["id"] == id).cloned()
}

fn patterns(e: &Value, k: &str) -> Vec<regex::Regex> {
    e[k].as_array().map(|a| a.iter().filter_map(|p| p.as_str().and_then(|p| regex::Regex::new(p).ok())).collect()).unwrap_or_default()
}

/// pickAsset: the right file from a release's list for this computer; the highest CUDA version wins. CUDA runtime
/// files (cudart-...) are never the engine itself.
pub fn pick_asset(assets: &[Value], e: &Value, nvidia: bool) -> Option<Value> {
    let runtime = regex::Regex::new("(?i)^cudart-").unwrap();
    let mut res = if nvidia { patterns(e, "nvidia") } else { vec![] };
    res.extend(patterns(e, "other"));
    for re in res {
        let name = |a: &Value| js::string(get(a, "name"));
        let mut hits: Vec<&Value> = assets.iter().filter(|a| re.is_match(&name(a)) && !runtime.is_match(&name(a))).collect();
        if hits.is_empty() {
            continue;
        }
        let ver = |n: &str| -> f64 {
            let Some(c) = re.captures(n) else { return 0.0 };
            match c.get(1).or_else(|| c.get(2)) {
                Some(m) => js::str_number(m.as_str()),
                None => 0.0,
            }
        };
        // A stable sort, highest version first (NaN compares as equal, as JavaScript's comparator gives NaN).
        hits.sort_by(|a, b| {
            let d = ver(&name(b)) - ver(&name(a));
            if d > 0.0 {
                std::cmp::Ordering::Greater
            } else if d < 0.0 {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        });
        return Some(hits[0].clone());
    }
    None
}

/// assetPrint: a download's fingerprint (GitHub's sha256, else its id, size and upload time).
pub fn asset_print(a: &Value) -> String {
    if truthy(get(a, "digest")) {
        return js::string(get(a, "digest"));
    }
    let part = |k: &str| match get(a, k) {
        None | Some(Value::Null) => String::new(),
        v => js::string(v),
    };
    format!("{}:{}:{}", part("id"), part("size"), part("updated_at"))
}

/// Date.parse of an ISO time GitHub or a marker writes ("2026-11-02T10:11:12Z", with or without milliseconds).
pub(crate) fn iso_ms(s: &str) -> f64 {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| -> Option<i64> { s.get(r).filter(|t| t.bytes().all(|c| c.is_ascii_digit())).and_then(|t| t.parse().ok()) };
    let (Some(y), Some(mo), Some(d)) = (digits(0..4), digits(5..7), digits(8..10)) else { return f64::NAN };
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return f64::NAN;
    }
    let (mut h, mut mi, mut sec, mut ms) = (0, 0, 0, 0.0);
    if s.len() > 10 {
        if b.get(10) != Some(&b'T') {
            return f64::NAN;
        }
        let (Some(a), Some(c)) = (digits(11..13), digits(14..16)) else { return f64::NAN };
        h = a;
        mi = c;
        let mut i = 16;
        if b.get(16) == Some(&b':') {
            let Some(x) = digits(17..19) else { return f64::NAN };
            sec = x;
            i = 19;
            if b.get(19) == Some(&b'.') {
                let end = s[20..].find(|c: char| !c.is_ascii_digit()).map(|n| n + 20).unwrap_or(s.len());
                ms = format!("0.{}", &s[20..end]).parse::<f64>().unwrap_or(0.0) * 1000.0;
                ms = ms.floor();
                i = end;
            }
        }
        if &s[i..] != "Z" && !s[i..].is_empty() {
            return f64::NAN;
        }
    }
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    ((days * 86400 + h * 3600 + mi * 60 + sec) * 1000) as f64 + ms
}

/// isNewer: whether the release on GitHub is newer than the install marker.
pub fn is_newer(mark: &Value, rel: &Value, asset: &Value) -> bool {
    if !truthy(get(mark, "version")) {
        return true;
    }
    if mark["version"] != rel["tag_name"] {
        return true;
    }
    if truthy(get(mark, "print")) {
        return js::string(get(mark, "print")) != asset_print(asset);
    }
    let s = |v: Option<&Value>| if truthy(v) { js::string(v) } else { String::new() };
    let up = iso_ms(&s(get(asset, "updated_at")));
    let at = iso_ms(&s(get(mark, "at")));
    up.is_finite() && at.is_finite() && up > at
}

fn gh_get(out: &dyn Outside, m: &Machine, e: &Value, url: &str) -> Result<Value, String> {
    let mut h = vec![("user-agent".to_string(), "Bob".to_string()), ("accept".to_string(), "application/vnd.github+json".to_string())];
    if let Some(t) = m.env.get("BOB_BUNDLE_TOKEN").filter(|t| !t.is_empty()) {
        h.push(("authorization".into(), format!("Bearer {t}")));
    }
    let r = out.get(url, &h)?;
    if !(200..300).contains(&r.status) {
        return Err(format!("GitHub didn't answer for {} ({}). Try again in a few minutes.", js::string(get(e, "name")), r.status));
    }
    serde_json::from_str(&r.body).map_err(|x| x.to_string())
}

fn repo(e: &Value) -> String {
    e["repo"].as_str().filter(|s| !s.is_empty()).unwrap_or("undefined").to_string()
}

/// findRelease: the pinned release, or the newest of the last 15 with a build for this computer.
pub fn find_release(out: &dyn Outside, m: &Machine, e: &Value, nvidia: bool) -> Result<(Value, Value), String> {
    let name = js::string(get(e, "name"));
    let assets = |rel: &Value| rel["assets"].as_array().cloned().unwrap_or_default();
    let tag = e["tag"].as_str().unwrap_or("");
    if !tag.is_empty() {
        let copy = table()["copyRepo"].as_str().unwrap_or("");
        let use_copy = e["id"] == "llamacpp" && e["tested"] == tag && !copy.is_empty();
        let mut rel = match gh_get(out, m, e, &format!("https://api.github.com/repos/{}/releases/tags/{tag}", repo(e))) {
            Ok(r) => r,
            Err(err) => {
                if !use_copy {
                    return Err(err);
                }
                let r = gh_get(out, m, e, &format!("https://api.github.com/repos/{copy}/releases/tags/llama.cpp-{tag}")).map_err(|_| err)?;
                let mut r = if r.is_object() { r } else { json!({}) };
                r["tag_name"] = json!(tag);
                r["savedCopy"] = json!(true);
                r
            }
        };
        if !rel.is_object() {
            rel = json!({});
        }
        let asset = pick_asset(&assets(&rel), e, nvidia).ok_or_else(|| format!("The pinned {name} release ({tag}) has no build for this replicant matrix."))?;
        return Ok((rel, asset));
    }
    let list = gh_get(out, m, e, &format!("https://api.github.com/repos/{}/releases?per_page=15", repo(e)))?;
    for rel in list.as_array().cloned().unwrap_or_default() {
        if truthy(get(&rel, "draft")) {
            continue;
        }
        if let Some(asset) = pick_asset(&assets(&rel), e, nvidia) {
            return Ok((rel, asset));
        }
    }
    Err(format!("None of the last 15 {name} releases has a build for this replicant matrix, so there's nothing safe to install. Clicking again won't help; Bob will pick it up once the project posts one."))
}

/// latestEngine: what's installed against the newest release for this computer.
pub fn latest_engine(cfg: &Value, m: &Machine, out: &dyn Outside, id: &str, nvidia: bool) -> Result<Value, String> {
    let e = engine_for(m, id).ok_or("No such engine.")?;
    if truthy(get(&e, "unavailable")) {
        return Err(js::string(get(&e, "unavailable")));
    }
    let (rel, asset) = find_release(out, m, &e, nvidia)?;
    let folder = PathBuf::from(cfg["agentDir"].as_str().unwrap_or("")).join(js::string(get(&e, "dir")));
    let mut mark = js::read_json_strict(&folder.join(format!("bob-{id}.json"))).filter(|v| truthy(Some(v)));
    let mut unmarked = false;
    if mark.is_none() {
        let exe = folder.join(js::string(get(&e, "exe")));
        if let Ok(t) = std::fs::metadata(&exe).and_then(|x| x.modified()) {
            let ms = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
            mark = Some(json!({ "version": rel["tag_name"], "at": js::iso_time(ms) }));
            unmarked = true;
        }
    }
    let mark = mark.unwrap_or(Value::Null);
    let newer = is_newer(&mark, &rel, &asset);
    let rebuilt = !unmarked && truthy(get(&mark, "version")) && mark["version"] == rel["tag_name"] && newer;
    let installed = if unmarked { Value::Null } else if truthy(get(&mark, "version")) { mark["version"].clone() } else { Value::Null };
    let mut o = serde_json::Map::new();
    o.insert("id".into(), json!(id));
    o.insert("installed".into(), installed);
    o.insert("tested".into(), if truthy(get(&e, "tested")) { e["tested"].clone() } else { Value::Null });
    // A field GitHub left out is undefined in Node, and so left out of its answer.
    if let Some(t) = rel.get("tag_name") {
        o.insert("latest".into(), t.clone());
    }
    if let Some(n) = asset.get("name") {
        o.insert("asset".into(), n.clone());
    }
    o.insert("print".into(), json!(asset_print(&asset)));
    o.insert("newer".into(), json!(newer));
    o.insert("rebuilt".into(), json!(rebuilt));
    let mut v = Value::Object(o);
    js::normalize(&mut v);
    Ok(v)
}

/// Whether the computer's graphics card is NVIDIA's (/nvidia|geforce|rtx/i on its name).
pub fn has_nvidia(m: &Machine) -> bool {
    let name = m.gpu.as_ref().map(|g| js::string(get(g, "name"))).filter(|_| m.gpu.as_ref().is_some_and(|g| truthy(get(g, "name")))).unwrap_or_default();
    regex::Regex::new("(?i)nvidia|geforce|rtx").unwrap().is_match(&name)
}

/// GET /api/engines/latest?id=<engine>: 502 with the reason when it can't be told.
pub fn latest(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let id = c.q("id").unwrap_or("");
    match latest_engine(&cfg, &b.machine, b.outside.as_ref(), id, has_nvidia(&b.machine)) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(502, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::WebReply;
    use std::sync::Mutex;
    use std::time::Duration;

    /// Dec 17 2026: Lamplight 51 (50 plus GUPPI's fit counting the MTP draft and the card's real free memory, patch 0328)
    /// from its own repository, under its release names, checked against the release's .sha256 files; its release number
    /// reads as 51, so every "from Lamplight N" gate holds.
    #[test]
    fn lamplight_51_is_the_pinned_engine() {
        let mut m = Machine::test();
        for (platform, file, print) in [
            ("win32", "lamplight-51b12359-win-x64.zip", "sha256:9d23fe2fb3b51837e12585486d7e3ab6e8433efa24fc4407e85a37302aa8c013"),
            ("linux", "lamplight-51b12359-linux-x64.tar.gz", "sha256:1c9276ce76be386f5e0e3b695f4f1da18828666f1d7d298b514ef104fc264ac1"),
        ] {
            m.platform = platform.into();
            m.arch = "x64".into();
            assert_eq!(brain_engine_pin(&m), Some(("lamplight-51b12359".to_string(), print.to_string())));
            let e = engine_for(&m, "brainengine").unwrap();
            assert_eq!((e["repo"].as_str(), e["tag"].as_str()), (Some("MouseWurX/Lamplight"), Some("lamplight-51b12359")));
            let re = regex::Regex::new(e["other"][0].as_str().unwrap()).unwrap();
            assert!(re.is_match(file) && !re.is_match(&format!("{file}.sha256")), "{platform}: {re}");
        }
        assert_eq!(crate::engine::args::be_number("lamplight-51b12359"), 51);
    }

    struct Gh {
        pages: Vec<(String, u16, Value)>,
        asked: Mutex<Vec<String>>,
    }
    impl Outside for Gh {
        fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
            None
        }
        fn get(&self, url: &str, h: &[(String, String)]) -> Result<WebReply, String> {
            assert!(h.iter().any(|(k, v)| k == "user-agent" && v == "Bob"));
            self.asked.lock().unwrap().push(url.to_string());
            match self.pages.iter().find(|(u, _, _)| u == url) {
                Some((_, s, b)) => Ok(WebReply { status: *s, body: b.to_string() }),
                None => Err("fetch failed".into()),
            }
        }
    }

    fn machine(platform: &str, gpu: Option<Value>) -> Machine {
        let mut m = Machine::this_computer();
        m.platform = platform.into();
        m.arch = "x64".into();
        m.env.clear();
        m.gpu = gpu;
        m
    }

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ls-releases-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn the_newest_build_for_this_card_is_offered() {
        let root = temp("llama");
        std::fs::create_dir_all(root.join("llama.cpp")).unwrap();
        std::fs::write(root.join("llama.cpp/bob-llamacpp.json"), r#"{"version":"b12300","print":"sha256:old"}"#).unwrap();
        let cfg = json!({ "agentDir": root.to_string_lossy() });
        let rel = json!([
            { "tag_name": "b12400", "draft": true, "assets": [{ "name": "llama-b12400-bin-win-cuda-13.1-x64.zip" }] },
            { "tag_name": "b12390", "assets": [
                { "name": "cudart-llama-bin-win-cuda-13.1-x64.zip", "digest": "sha256:rt" },
                { "name": "llama-b12390-bin-win-cuda-12.4-x64.zip", "digest": "sha256:c12" },
                { "name": "llama-b12390-bin-win-cuda-13.1-x64.zip", "digest": "sha256:c13" },
                { "name": "llama-b12390-bin-win-vulkan-x64.zip", "id": 7, "size": 9, "updated_at": "2026-11-30T10:00:00Z" } ] }
        ]);
        let gh = Gh { pages: vec![("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=15".into(), 200, rel)], asked: Mutex::new(vec![]) };
        let card = machine("win32", Some(json!({ "name": "NVIDIA GeForce RTX 4080" })));
        assert!(has_nvidia(&card));
        let v = latest_engine(&cfg, &card, &gh, "llamacpp", true).unwrap();
        assert_eq!(v, json!({ "id": "llamacpp", "installed": "b12300", "tested": v["tested"], "latest": "b12390", "asset": "llama-b12390-bin-win-cuda-13.1-x64.zip", "print": "sha256:c13", "newer": true, "rebuilt": false }));
        let v = latest_engine(&cfg, &machine("win32", None), &gh, "llamacpp", false).unwrap();
        assert_eq!((v["asset"].as_str().unwrap(), v["print"].as_str().unwrap()), ("llama-b12390-bin-win-vulkan-x64.zip", "7:9:2026-11-30T10:00:00Z"));
        // The same release rebuilt: the marker's print differs.
        std::fs::write(root.join("llama.cpp/bob-llamacpp.json"), r#"{"version":"b12390","print":"sha256:old"}"#).unwrap();
        let v = latest_engine(&cfg, &card, &gh, "llamacpp", true).unwrap();
        assert_eq!((v["newer"].clone(), v["rebuilt"].clone()), (json!(true), json!(true)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pinned_release_and_the_reasons_it_cannot_be_told() {
        let root = temp("pin");
        std::fs::create_dir_all(root.join("brain-engine")).unwrap();
        std::fs::write(root.join("brain-engine/llama-server"), "x").unwrap();
        let cfg = json!({ "agentDir": root.to_string_lossy() });
        let linux = machine("linux", None);
        let e = engine_for(&linux, "brainengine").unwrap();
        let tag = e["tag"].as_str().unwrap().to_string();
        let url = format!("https://api.github.com/repos/MouseWurX/Lamplight/releases/tags/{tag}");
        let gh = Gh { pages: vec![(url.clone(), 200, json!({ "tag_name": tag, "assets": [{ "name": format!("{tag}-linux-x64.tar.gz"), "updated_at": "2020-01-01T00:00:00Z", "id": 1, "size": 2 }] }))], asked: Mutex::new(vec![]) };
        let v = latest_engine(&cfg, &linux, &gh, "brainengine", false).unwrap();
        // No marker but the program is there: its file time stands in, so only a file uploaded after it is newer.
        assert_eq!((v["installed"].clone(), v["newer"].clone(), v["rebuilt"].clone()), (Value::Null, json!(false), json!(false)));
        assert_eq!(latest_engine(&cfg, &linux, &gh, "nope", false), Err("No such engine.".into()));
        assert!(latest_engine(&cfg, &linux, &gh, "ffmpeg", false).unwrap_err().starts_with("On Linux, install FFmpeg"));
        let down = Gh { pages: vec![(url, 503, json!({}))], asked: Mutex::new(vec![]) };
        assert_eq!(latest_engine(&cfg, &linux, &down, "brainengine", false), Err("GitHub didn't answer for Brain Engine (503). Try again in a few minutes.".into()));
        let none = Gh { pages: vec![], asked: Mutex::new(vec![]) };
        assert_eq!(latest_engine(&cfg, &linux, &none, "brainengine", false), Err("fetch failed".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn times_read_as_date_parse_reads_them() {
        assert_eq!(iso_ms("1970-01-01T00:00:01Z"), 1000.0);
        assert_eq!(iso_ms("1970-01-02T00:00:00.250Z"), 86400250.0);
        assert_eq!(iso_ms("1970-01-02"), 86400000.0);
        assert!(iso_ms("").is_nan());
        assert!(is_newer(&json!({ "version": "a", "at": "2026-01-01T00:00:00.000Z" }), &json!({ "tag_name": "a" }), &json!({ "updated_at": "2026-02-01T00:00:00Z" })));
    }
}
