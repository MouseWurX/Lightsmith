//! The StarStrings customizer: MrKraken's community text pack for Star Citizen
//! (https://github.com/MrKraken/StarStrings), laid over your own game build's text with only the changes you pick.
//!
//! StarStrings ships the game's whole English text file (global.ini) with its changes in it, rebuilt for each patch.
//! Copied in by hand, it goes stale the moment the game updates: text the new build added is missing, so contracts
//! show up blank. This builds the file instead:
//! 1. the game's own text comes out of your install (Data.p4k, read-only, zipread.rs);
//! 2. the latest StarStrings release is downloaded from its GitHub releases, with its per-area lists of changed lines
//!    (src/For_Tool_Creators);
//! 3. every line StarStrings changed is put on the game's text if you picked its area, so text the game added since is
//!    always there;
//! 4. while StarStrings is for an older build than your game, a line it changed is only used if the game hasn't changed
//!    that line since (checked against the game's text saved when the two last matched); the rest stay as the game
//!    has them until StarStrings catches up;
//! 5. the result goes to <channel>/data/Localization/english/global.ini with `g_language = english` in user.cfg.
//!    Restore takes both out again and puts back any global.ini you had before.
//!
//! StarStrings has no licence file, so none of its text is kept in this plugin: it is downloaded from MrKraken's
//! releases each time, as a player would, and credited on the page. The game's text belongs to Cloud Imperium.
//! Unproven in our lab, as we have yet to test with the game installed.
use crate::store::Fetch;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The areas you pick from, in the order shown. Each is one switch.
pub const AREAS: &[(&str, &str, &str)] = &[
    ("contracts", "Contracts", "Blueprint pools and [BP] in titles, reputation, hauling routes, ships to expect, cooldowns and debug names."),
    ("components", "Component tags", "Type, size and grade in front of component names, such as Mil/1/D Tundra."),
    ("ordnance", "Missile tags", "Damage type and size in front of missile names, such as [EM1] Pioneer-G."),
    ("mining", "Mining", "RS values on ore names, shorter names on the mining screen, the mining guide by rarity and refuelling tips."),
    ("illegal", "Illegal goods", "[!] in front of illegal goods."),
    ("other", "Everything else", "StarStrings' other changes, such as shorter multi-tool attachment names."),
];

/// The per-area files StarStrings publishes beside its release. "illegal" and "other" are told apart by the text.
const AREA_FILES: &[&str] = &["contracts", "components", "ordnance", "mining"];

const REPO: &str = "https://github.com/MrKraken/StarStrings";

/// The release and branch StarStrings publishes for a game channel: LIVE, or its PTU build for the test channels.
pub fn source(channel: &str) -> (String, &'static str) {
    if channel.eq_ignore_ascii_case("LIVE") {
        (format!("{REPO}/releases/download/latest/StarStrings-LIVE.zip"), "master")
    } else {
        (format!("{REPO}/releases/download/latest-ptu/StarStrings-PTU.zip"), "sc-ptu")
    }
}

fn area_url(branch: &str, area: &str) -> String {
    format!("https://raw.githubusercontent.com/MrKraken/StarStrings/{branch}/src/For_Tool_Creators/{area}.ini")
}

/// The readme on the release's branch, which names the game build StarStrings is for (the release zip has no readme).
fn readme_url(branch: &str) -> String { format!("https://raw.githubusercontent.com/MrKraken/StarStrings/{branch}/readme.md") }

/// Which areas are on. All on unless you turn one off.
#[derive(Clone, Debug, PartialEq)]
pub struct Picks(pub Vec<bool>);

impl Default for Picks { fn default() -> Self { Picks(vec![true; AREAS.len()]) } }

impl Picks {
    pub fn on(&self, area: usize) -> bool { self.0.get(area).copied().unwrap_or(true) }
    pub fn to_json(&self) -> Value { json!(AREAS.iter().enumerate().filter(|(i, _)| !self.on(*i)).map(|(_, a)| a.0).collect::<Vec<_>>()) }
    /// From the list of areas you turned off.
    pub fn from_json(v: &Value) -> Picks {
        let off: Vec<&str> = v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        Picks(AREAS.iter().map(|a| !off.contains(&a.0)).collect())
    }
}

/// A game build: its branch ("sc-alpha-4.10.3") and change number (13165946).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Build { pub branch: String, pub change: u64 }

impl Build {
    /// "4.10.3 (13165946)", or "unknown".
    pub fn label(&self) -> String {
        let v = self.branch.trim_start_matches("sc-alpha-").trim_start_matches("sc-");
        match (v.is_empty(), self.change) { (_, 0) if v.is_empty() => "unknown".into(), (true, c) => c.to_string(), (false, 0) => v.into(), (false, c) => format!("{v} ({c})") }
    }
    pub fn known(&self) -> bool { self.change > 0 }
}

/// The build StarStrings names in its readme: "Build: sc-alpha-4.10.3_live_13165946".
pub fn starstrings_build(readme: &str) -> Build {
    let Some(i) = readme.find("sc-alpha-") else { return Build::default() };
    let word: String = readme[i..].chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
    let mut parts = word.split('_');
    let branch = parts.next().unwrap_or("").to_string();
    let change = word.rsplit('_').next().and_then(|n| n.parse().ok()).unwrap_or(0);
    Build { branch, change }
}

/// The build a channel folder holds, from the build_manifest.id the launcher writes there (JSON with "Branch" and
/// "RequestedP4ChangeNum" under "Data"). Field names as players and tools have reported them; unproven in our lab.
pub fn game_build(manifest: &str) -> Build {
    let v: Value = serde_json::from_str(manifest.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
    let d = if v["Data"].is_object() { &v["Data"] } else { &v };
    let change = match &d["RequestedP4ChangeNum"] { Value::String(s) => s.trim().parse().unwrap_or(0), Value::Number(n) => n.as_u64().unwrap_or(0), _ => 0 };
    Build { branch: d["Branch"].as_str().unwrap_or("").to_string(), change }
}

/// One line of a global.ini: the key as written (",P" and all) and its value.
fn split(line: &str) -> Option<(&str, &str)> {
    let l = line.trim_end_matches(['\r', '\n']);
    let (k, v) = l.split_once('=')?;
    (!k.trim().is_empty() && !k.trim_start().starts_with(';')).then_some((k, v))
}

/// Keys and values of a global.ini, the byte-order mark left off.
pub fn parse(text: &str) -> HashMap<String, String> {
    text.trim_start_matches('\u{feff}').lines().filter_map(split).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// The game's text for the lines StarStrings changed, saved when the two were for the same build, so a later game
/// build can be checked line by line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Base { pub change: u64, pub stock: HashMap<String, String> }

impl Base {
    pub fn to_json(&self) -> Value { json!({ "change": self.change, "stock": self.stock }) }
    pub fn from_json(v: &Value) -> Base {
        Base {
            change: v["change"].as_u64().unwrap_or(0),
            stock: v["stock"].as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default(),
        }
    }
}

/// What a build came to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The finished global.ini.
    pub text: String,
    /// Lines used, per area (same order as [`AREAS`]).
    pub used: Vec<usize>,
    /// Lines left as the game has them because the game changed them after StarStrings' build, or no longer has them.
    pub held: usize,
    /// Lines from an older StarStrings build used without a saved base to check them against.
    pub unchecked: usize,
    /// The base to save, when StarStrings and the game are on the same build.
    pub base: Option<Base>,
}

/// The area a changed line belongs to.
fn area_of(key: &str, value: &str, lists: &[HashSet<String>]) -> usize {
    if let Some(i) = lists.iter().position(|s| s.contains(key)) { return i; }
    if value.trim_start().starts_with("[!]") { 4 } else { 5 }
}

/// The game's text with the StarStrings lines you picked laid over it. `lists` are the per-area key lists
/// (contracts, components, ordnance, mining; missing ones count as empty). `base` is the saved base, if any.
pub fn plan(stock: &str, ss: &str, lists: &[HashSet<String>], picks: &Picks, game: &Build, ss_build: &Build, base: Option<&Base>) -> Plan {
    let ss = parse(ss);
    let stock_map = parse(stock);
    // Same build, or one of them unknown: everything StarStrings changed is its own change.
    let same = !game.known() || !ss_build.known() || game.change == ss_build.change;
    let base = base.filter(|b| b.change == ss_build.change && ss_build.known());
    let mut put: HashMap<&str, &str> = HashMap::new();
    let mut p = Plan { used: vec![0; AREAS.len()], ..Plan::default() };
    let mut new_base = HashMap::new();
    for (k, v) in &ss {
        let Some(game_v) = stock_map.get(k) else {
            // The game no longer has this line (or never did): it can't be shown, so it is left out.
            if lists.iter().any(|l| l.contains(k)) { p.held += 1; }
            continue;
        };
        if game_v == v { continue; }
        let area = area_of(k, v, lists);
        if same {
            new_base.insert(k.clone(), game_v.clone());
        } else if let Some(b) = base {
            match b.stock.get(k) {
                Some(was) if was == game_v => {}
                Some(_) => { p.held += 1; continue; }
                // Not one of StarStrings' changes: the game changed it since.
                None => continue,
            }
        } else if area == 5 {
            // Without a base, a difference outside StarStrings' own lists may be the game's newer text.
            p.held += 1;
            continue;
        } else {
            p.unchecked += 1;
        }
        if picks.on(area) {
            p.used[area] += 1;
            put.insert(k.as_str(), v.as_str());
        }
    }
    if same && game.known() && ss_build.known() { p.base = Some(Base { change: ss_build.change, stock: new_base }); }
    let bom = stock.starts_with('\u{feff}');
    let mut out = String::with_capacity(stock.len() + stock.len() / 8);
    if bom { out.push('\u{feff}'); }
    for line in stock.trim_start_matches('\u{feff}').split_inclusive('\n') {
        match split(line).and_then(|(k, _)| put.get(k).map(|v| (k, v))) {
            Some((k, v)) => {
                let end = &line[line.trim_end_matches(['\r', '\n']).len()..];
                out.push_str(k);
                out.push('=');
                out.push_str(v);
                out.push_str(end);
            }
            None => out.push_str(line),
        }
    }
    p.text = out;
    p
}

// ---- user.cfg: the language line ----

const BEGIN: &str = "; Lightsmith game text: begin (Restore in TACCO removes this block)";
const END: &str = "; Lightsmith game text: end";

/// Whether the text already sets the game's language on a line of its own.
fn sets_language(text: &str) -> bool {
    text.lines().any(|l| { let l = l.trim(); !l.starts_with(';') && l.to_ascii_lowercase().starts_with("g_language") && !l.to_ascii_lowercase().starts_with("g_languageaudio") })
}

/// user.cfg with `g_language = english` added, unless it already sets a language (yours is kept).
pub fn lang_add(text: &str) -> String {
    if sets_language(text) { return text.to_string(); }
    let nl = if text.contains("\r\n") || (text.is_empty() && cfg!(windows)) { "\r\n" } else { "\n" };
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') { out.push_str(nl); }
    out.push_str(&format!("{BEGIN}{nl}g_language = english{nl}{END}{nl}"));
    out
}

/// user.cfg with our language block taken out. Text without it comes back unchanged.
pub fn lang_undo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare == BEGIN { inside = true; continue; }
        if inside { if bare == END { inside = false; } continue; }
        out.push_str(line);
    }
    out
}

// ---- the whole job: download, build, install, restore ----

/// What is installed, kept in the plugin's data folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Installed { pub channel: String, pub sha256: String, pub game: Build, pub starstrings: Build, pub had_own: bool }

impl Installed {
    pub fn to_json(&self) -> Value {
        json!({ "channel": self.channel, "sha256": self.sha256, "game_branch": self.game.branch, "game_change": self.game.change,
            "starstrings_branch": self.starstrings.branch, "starstrings_change": self.starstrings.change, "had_own": self.had_own })
    }
    pub fn from_json(v: &Value) -> Option<Installed> {
        Some(Installed {
            channel: v["channel"].as_str()?.to_string(),
            sha256: v["sha256"].as_str()?.to_string(),
            game: Build { branch: v["game_branch"].as_str().unwrap_or("").into(), change: v["game_change"].as_u64().unwrap_or(0) },
            starstrings: Build { branch: v["starstrings_branch"].as_str().unwrap_or("").into(), change: v["starstrings_change"].as_u64().unwrap_or(0) },
            had_own: v["had_own"].as_bool().unwrap_or(false),
        })
    }
}

/// Where things are for one channel of the game, and where the plugin keeps its records.
pub struct Paths { pub channel_dir: PathBuf, pub data_dir: PathBuf }

impl Paths {
    pub fn new(game_dir: &Path, channel: &str, data_dir: &Path) -> Paths { Paths { channel_dir: game_dir.join(channel), data_dir: data_dir.join("starstrings") } }
    pub fn target(&self) -> PathBuf { self.channel_dir.join("data").join("Localization").join("english").join("global.ini") }
    pub fn backup(&self) -> PathBuf { self.target().with_file_name("global.ini.lightsmith-backup") }
    pub fn user_cfg(&self) -> PathBuf { self.channel_dir.join("user.cfg") }
    pub fn p4k(&self) -> PathBuf { self.channel_dir.join("Data.p4k") }
    pub fn manifest(&self) -> PathBuf { self.channel_dir.join("build_manifest.id") }
    fn record(&self) -> PathBuf { self.data_dir.join("installed.json") }
    fn base(&self) -> PathBuf { self.data_dir.join("base.json") }
    pub fn mining(&self) -> PathBuf { self.data_dir.join("mining-rs.json") }
    pub fn installed(&self) -> Option<Installed> {
        std::fs::read_to_string(self.record()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| Installed::from_json(&v))
    }
    pub fn game_build(&self) -> Build { std::fs::read_to_string(self.manifest()).map(|t| game_build(&t)).unwrap_or_default() }
}

/// How an install went, for the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Report { pub summary: String, pub warn: bool, pub mining: Option<Value> }

fn text_of(bytes: Vec<u8>, what: &str) -> Result<String, String> { String::from_utf8(bytes).map_err(|_| format!("{what} isn't UTF-8 text")) }

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(|e| format!("can't make {} ({e})", d.display()))?; }
    let tmp = path.with_extension("lightsmith-tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("can't write {} ({e})", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| { let _ = std::fs::remove_file(&tmp); format!("can't write {} ({e})", path.display()) })
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); } out.push(c); }
    out
}

/// Downloads StarStrings for the channel, builds the file from the game's own text with your picks, and installs it.
pub fn install(paths: &Paths, channel: &str, picks: &Picks, fetch: &dyn Fetch) -> Result<Report, String> {
    // 1. The game's own text.
    let p4k = paths.p4k();
    let mut f = std::fs::File::open(&p4k).map_err(|e| format!("Can't open {} ({e}). Check the game folder and channel.", p4k.display()))?;
    let stock = super::zipread::read(&mut f, "Data/Localization/english/global.ini")?.ok_or("The game's archive has no English text file.")?;
    let stock = text_of(stock, "The game's text")?;
    let game = paths.game_build();
    // 2. StarStrings, with its per-area lists.
    let (zip_url, branch) = source(channel);
    let zip = fetch.get(&zip_url, 64 * 1024 * 1024).map_err(|e| format!("StarStrings couldn't be downloaded: {e}"))?;
    let mut c = std::io::Cursor::new(zip);
    let ss = super::zipread::read(&mut c, "Data/Localization/english/global.ini")?.ok_or("The StarStrings download has no global.ini.")?;
    let ss = text_of(ss, "StarStrings")?;
    let readme = fetch.get(&readme_url(branch), 1024 * 1024).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let ss_build = starstrings_build(&readme);
    let mut missing_lists = 0;
    let lists: Vec<HashSet<String>> = AREA_FILES.iter().map(|a| match fetch.get(&area_url(branch, a), 16 * 1024 * 1024).ok().and_then(|b| String::from_utf8(b).ok()) {
        Some(t) => parse(&t).into_keys().collect(),
        None => { missing_lists += 1; HashSet::new() }
    }).collect();
    // 3. Build.
    let base = std::fs::read_to_string(paths.base()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| Base::from_json(&v));
    let p = plan(&stock, &ss, &lists, picks, &game, &ss_build, base.as_ref());
    // 4. Install: keep a global.ini that isn't ours, once.
    let target = paths.target();
    let before = paths.installed();
    let mut had_own = before.as_ref().is_some_and(|i| i.had_own);
    if let Ok(old) = std::fs::read(&target) {
        let ours = before.as_ref().is_some_and(|i| i.sha256 == crate::store::sha256_hex(&old));
        if !ours && !paths.backup().exists() {
            std::fs::rename(&target, paths.backup()).map_err(|e| format!("Your own global.ini couldn't be set aside ({e}), so nothing was changed."))?;
            had_own = true;
        }
    }
    write_atomic(&target, &p.text)?;
    let cfg = std::fs::read_to_string(paths.user_cfg()).unwrap_or_default();
    let with_lang = lang_add(&cfg);
    if with_lang != cfg { write_atomic(&paths.user_cfg(), &with_lang)?; }
    let rec = Installed { channel: channel.to_string(), sha256: crate::store::sha256_hex(p.text.as_bytes()), game: game.clone(), starstrings: ss_build.clone(), had_own };
    write_atomic(&paths.record(), &rec.to_json().to_string())?;
    if let Some(b) = &p.base { write_atomic(&paths.base(), &b.to_json().to_string())?; }
    // The newest RS numbers for the mining decoder, from StarStrings' ore names.
    let mining = super::mining::Table::default().updated_from(&ss, &ss_build.label());
    let mining = (!mining.ores.is_empty()).then(|| mining.to_json());
    if let Some(m) = &mining { let _ = write_atomic(&paths.mining(), &m.to_string()); }
    // 5. Say how it went.
    let used: usize = p.used.iter().sum();
    let mut s = format!("Installed in {channel} for game build {}: {} StarStrings lines used", game.label(), thousands(used));
    let mut warn = false;
    if game.known() && ss_build.known() && game.change != ss_build.change {
        s.push_str(&format!(". StarStrings is for build {}, so {} lines stay as the game has them until it catches up", ss_build.label(), thousands(p.held)));
        if p.unchecked > 0 { s.push_str(&format!(", and {} were used without a check against the older build", thousands(p.unchecked))); }
        warn = true;
    } else if p.held > 0 {
        s.push_str(&format!(", {} left out because the game no longer has them", thousands(p.held)));
    }
    s.push_str(". Restart the game to see it.");
    if missing_lists > 0 { s.push_str(" StarStrings' per-area lists couldn't all be downloaded, so some lines were put under Everything else."); warn = true; }
    if !game.known() { s.push_str(" The game's build couldn't be read, so TACCO can't tell when it updates."); warn = true; }
    if had_own && before.is_none() { s.push_str(" Your own global.ini was kept and comes back with Restore."); }
    Ok(Report { summary: s, warn, mining })
}

/// Takes the built file and the language line out, and puts back the global.ini you had before.
pub fn restore(paths: &Paths) -> Result<String, String> {
    let target = paths.target();
    let rec = paths.installed();
    let mut notes = Vec::new();
    if let Ok(now) = std::fs::read(&target) {
        if rec.as_ref().is_some_and(|r| r.sha256 == crate::store::sha256_hex(&now)) {
            std::fs::remove_file(&target).map_err(|e| format!("can't remove {} ({e})", target.display()))?;
        } else {
            notes.push("The global.ini there isn't the one TACCO built (it was changed since), so it was left as it is.");
        }
    }
    if paths.backup().exists() && !target.exists() {
        std::fs::rename(paths.backup(), &target).map_err(|e| format!("can't put your own global.ini back ({e})"))?;
        notes.push("Your own global.ini is back.");
    }
    if let Ok(cfg) = std::fs::read_to_string(paths.user_cfg()) {
        let undone = lang_undo(&cfg);
        if undone != cfg { write_atomic(&paths.user_cfg(), &undone)?; }
    }
    let _ = std::fs::remove_file(paths.record());
    Ok(format!("The game's own text is back. Restart the game to see it.{}", notes.iter().map(|n| format!(" {n}")).collect::<String>()))
}

/// Whether the game has updated since TACCO built the file, so it should build again.
pub fn needs_rebuild(paths: &Paths) -> bool {
    let (Some(rec), now) = (paths.installed(), paths.game_build()) else { return false };
    now.known() && now.change != rec.game.change
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::copilot::zipread::build::{archive, File};

    const STOCK: &str = "\u{feff}contract_a_title=Haul Cargo\r\ncontract_a_desc=Move boxes.\r\nitem_NameCOOL_Tundra=Tundra\r\nitem_drug=Widow\r\nitem_tool=TruHold Tractor Beam Attachment\r\nnew_in_game=Brand new text\r\n";
    const SS: &str = "\u{feff}contract_a_title=[BP] Haul Cargo\r\ncontract_a_desc=Move boxes.\\n\\nBlueprints: X\r\nitem_NameCOOL_Tundra=Mil/1/D Tundra\r\nitem_drug=[!] Widow\r\nitem_tool=Tractorbeam\r\nremoved_key=Old text\r\n";

    fn lists() -> Vec<HashSet<String>> {
        vec![["contract_a_title", "contract_a_desc"].iter().map(|s| s.to_string()).collect(), ["item_NameCOOL_Tundra"].iter().map(|s| s.to_string()).collect(), HashSet::new(), HashSet::new()]
    }
    fn b(change: u64) -> Build { Build { branch: "sc-alpha-4.10.3".into(), change } }

    #[test]
    fn same_build_lays_every_change_on_the_games_text() {
        let p = plan(STOCK, SS, &lists(), &Picks::default(), &b(100), &b(100), None);
        assert_eq!(p.text, "\u{feff}contract_a_title=[BP] Haul Cargo\r\ncontract_a_desc=Move boxes.\\n\\nBlueprints: X\r\nitem_NameCOOL_Tundra=Mil/1/D Tundra\r\nitem_drug=[!] Widow\r\nitem_tool=Tractorbeam\r\nnew_in_game=Brand new text\r\n");
        assert_eq!(p.used, vec![2, 1, 0, 0, 1, 1]);
        assert_eq!(p.held, 0);
        let base = p.base.unwrap();
        assert_eq!(base.change, 100);
        assert_eq!(base.stock.get("item_drug").map(String::as_str), Some("Widow"));
    }

    #[test]
    fn areas_you_turn_off_keep_the_games_text() {
        let mut picks = Picks::default();
        picks.0[0] = false;
        picks.0[4] = false;
        let p = plan(STOCK, SS, &lists(), &picks, &b(100), &b(100), None);
        assert!(p.text.contains("contract_a_title=Haul Cargo\r\n") && p.text.contains("item_drug=Widow\r\n") && p.text.contains("Mil/1/D Tundra"));
        assert_eq!(Picks::from_json(&picks.to_json()), picks);
        assert_eq!(picks.to_json(), json!(["contracts", "illegal"]));
    }

    #[test]
    fn a_newer_game_keeps_its_changes_and_new_text() {
        // The game's next build: it rewrote the contract text and the drug's name, and added a line.
        let newer = STOCK.replace("Move boxes.", "Move crates.").replace("item_drug=Widow", "item_drug=Widow-X").replace("new_in_game=Brand new text\r\n", "new_in_game=Brand new text\r\nnewer=More\r\n");
        let base = plan(STOCK, SS, &lists(), &Picks::default(), &b(100), &b(100), None).base.unwrap();
        let p = plan(&newer, SS, &lists(), &Picks::default(), &b(200), &b(100), Some(&base));
        assert!(p.text.contains("contract_a_title=[BP] Haul Cargo\r\n"), "unchanged by the game: StarStrings' line is used");
        assert!(p.text.contains("contract_a_desc=Move crates.\r\n"), "changed by the game: its new text stays");
        assert!(p.text.contains("item_drug=Widow-X\r\n") && p.text.contains("newer=More\r\n"));
        assert_eq!((p.held, p.unchecked, p.base.is_none()), (2, 0, true));
        // Without a saved base: StarStrings' listed lines are used unchecked, unlisted differences stay the game's.
        let p = plan(&newer, SS, &lists(), &Picks::default(), &b(200), &b(100), None);
        assert!(p.text.contains("contract_a_desc=Move boxes.\\n\\nBlueprints: X\r\n") && p.text.contains("item_tool=TruHold"));
        assert_eq!((p.unchecked, p.used[5]), (4, 0));
    }

    #[test]
    fn builds_are_read_from_the_readme_and_the_manifest() {
        assert_eq!(starstrings_build("### Star Citizen [Build: sc-alpha-4.10.3_live_13165946]**"), Build { branch: "sc-alpha-4.10.3".into(), change: 13165946 });
        let g = game_build(r#"{"Data":{"Branch":"sc-alpha-4.10.3","RequestedP4ChangeNum":"13165946","Version":"4.10.3.13165946"}}"#);
        assert_eq!(g.label(), "4.10.3 (13165946)");
        assert!(!game_build("not json").known());
    }

    #[test]
    fn the_language_line_is_added_once_and_undone_exactly() {
        let mine = "r_displayInfo = 1\r\n";
        let added = lang_add(mine);
        assert_eq!(added, format!("r_displayInfo = 1\r\n{BEGIN}\r\ng_language = english\r\n{END}\r\n"));
        assert_eq!(lang_add(&added), added);
        assert_eq!(lang_undo(&added), mine);
        assert_eq!(lang_add("g_language = german\n"), "g_language = german\n");
        assert!(lang_add("g_languageAudio = english\n").contains("g_language = english"));
    }

    struct FakeNet { zip: Vec<u8> }
    impl Fetch for FakeNet {
        fn get(&self, url: &str, _max: u64) -> Result<Vec<u8>, String> {
            if url.ends_with("StarStrings-LIVE.zip") { return Ok(self.zip.clone()); }
            if url.ends_with("/master/readme.md") { return Ok(b"### Star Citizen [Build: sc-alpha-4.10.3_live_100]**".to_vec()); }
            if url.ends_with("/master/src/For_Tool_Creators/contracts.ini") { return Ok(b"\xEF\xBB\xBFcontract_a_title=x\ncontract_a_desc=y\n".to_vec()); }
            if url.ends_with("/master/src/For_Tool_Creators/components.ini") { return Ok(b"item_NameCOOL_Tundra=x\n".to_vec()); }
            Err(format!("{url} answered 404"))
        }
    }

    #[test]
    fn install_then_restore_on_a_pretend_game_folder() {
        let root = std::env::temp_dir().join(format!("tacco-strings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (game, data) = (root.join("game"), root.join("data"));
        let live = game.join("LIVE");
        std::fs::create_dir_all(live.join("data/Localization/english")).unwrap();
        std::fs::write(live.join("Data.p4k"), archive(&[File { name: "Data/Localization/english/global.ini", body: STOCK.as_bytes(), method: 100, encrypted: false }], true)).unwrap();
        std::fs::write(live.join("build_manifest.id"), r#"{"Data":{"Branch":"sc-alpha-4.10.3","RequestedP4ChangeNum":"100"}}"#).unwrap();
        std::fs::write(live.join("user.cfg"), "r_displayInfo = 1\r\n").unwrap();
        std::fs::write(live.join("data/Localization/english/global.ini"), "mine=yes\r\n").unwrap();
        let net = FakeNet { zip: archive(&[File { name: "USER.cfg", body: b"g_language = english", method: 0, encrypted: false }, File { name: "Data/Localization/english/global.ini", body: SS.as_bytes(), method: 8, encrypted: false }], false) };
        let paths = Paths::new(&game, "LIVE", &data);

        let r = install(&paths, "LIVE", &Picks::default(), &net).unwrap();
        assert!(r.summary.starts_with("Installed in LIVE for game build 4.10.3 (100): 5 StarStrings lines used."), "{}", r.summary);
        assert!(r.summary.contains("Your own global.ini was kept"));
        let built = std::fs::read_to_string(paths.target()).unwrap();
        assert!(built.contains("[BP] Haul Cargo") && built.contains("new_in_game=Brand new text"));
        assert_eq!(std::fs::read_to_string(paths.backup()).unwrap(), "mine=yes\r\n");
        assert!(std::fs::read_to_string(paths.user_cfg()).unwrap().contains("g_language = english"));
        assert!(!needs_rebuild(&paths));
        // Building again replaces our own file and leaves the backup alone.
        install(&paths, "LIVE", &Picks::default(), &net).unwrap();
        assert_eq!(std::fs::read_to_string(paths.backup()).unwrap(), "mine=yes\r\n");
        // The game updates: TACCO notices.
        std::fs::write(live.join("build_manifest.id"), r#"{"Data":{"Branch":"sc-alpha-4.10.3","RequestedP4ChangeNum":"200"}}"#).unwrap();
        assert!(needs_rebuild(&paths));

        let said = restore(&paths).unwrap();
        assert!(said.contains("Your own global.ini is back"), "{said}");
        assert_eq!(std::fs::read_to_string(paths.target()).unwrap(), "mine=yes\r\n");
        assert_eq!(std::fs::read_to_string(paths.user_cfg()).unwrap(), "r_displayInfo = 1\r\n");
        assert!(paths.installed().is_none() && !paths.backup().exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
