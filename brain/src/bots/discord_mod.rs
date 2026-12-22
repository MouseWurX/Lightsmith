// Keep order on Discord (discord-mod.js; Settings, Connectors, Discord, Keep order). Off unless switched on.
//
// Plain rules in code; no model is loaded for any of it:
//   - deletes spam (a flood, the same message again and again, mass mentions), scam links, slurs and the owner's own
//     blocked words, then warns the person;
//   - warnings add up: after a few, a timeout that doubles each time; after more, a kick, then a ban;
//   - kicks and bans wait for the owner's OK (Settings, the discord_mod tool, or buttons in Discord DMs) unless that is
//     switched off. While one waits, the person sits in a one-hour timeout;
//   - raid guard: many people joining at once puts slow mode on every watched channel for a while, then takes it off;
//   - welcome: a message for each new member, with an "I agree" button that gives them the role picked;
//   - roles people may give themselves (!role), reports from anyone (!report), and commands for moderators;
//   - unclear cases are flagged for the owner, never acted on alone. With "Ask a model about unclear cases" on (off), a
//     model reads them once and may only delete and warn; it can never time out, kick or ban.
// Every action lands in the moderation log here and, if one is picked, in a log channel on the server.

use super::discord::{id_list, is_id, name_of, presser, str_of, Discord, With, OUT};
use super::room_gate::clean as plain;
use super::slur_hashes;
use super::Reply;
use crate::agent::live::KeepOrder;
use crate::js;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

pub const FILE: &str = "discord-mod.json";
pub const REVIEW_SESSION: &str = "guest-discord-modcheck";
/// Who a rule's own action is by, in the log.
const APP: &str = "Lightsmith";
const MAX_TIMEOUT_MIN: i64 = 28 * 24 * 60; // Discord's longest timeout
const HOLD_MIN: i64 = 60; // the timeout while a kick or ban waits
const FLOOD_WINDOW: i64 = 10_000;
const DUPE_WINDOW: i64 = 60_000;
const RAID_WINDOW: i64 = 60_000;
const NEW_MEMBER_MS: i64 = 10 * 60_000;
const NOTICE_MS: u64 = 30_000; // a warning notice tidies itself away
const KEEP_LOG: usize = 300;
const KEEP_FLAGS: usize = 100;
const KEEP_PENDING: usize = 50;
/// What makes someone a moderator here: Administrator, Manage Server, Manage Messages, Kick, Ban, Timeout members.
const MOD_PERMS: u64 = 1 << 3 | 1 << 5 | 1 << 13 | 1 << 1 | 1 << 2 | 1 << 40;
/// GUILD_MEMBERS, privileged: only asked for when Welcome or Raid guard is on.
const MEMBERS_INTENT: u64 = 1 << 1;

const SWITCHES: &[(&str, bool)] = &[("enabled", false), ("spam", true), ("scamLinks", true), ("slurs", true), ("invites", false), ("needOk", true), ("raid", false), ("welcome", false), ("reports", true), ("askBrain", false)];
/// name, default, lowest, highest
const NUMS: &[(&str, i64, i64, i64)] = &[
    ("floodCount", 5, 2, 50),
    ("dupeCount", 3, 2, 20),
    ("mentionCount", 5, 2, 50),
    ("warnTimeout", 2, 0, 20),
    ("timeoutMinutes", 10, 1, 10080),
    ("kickAt", 4, 0, 50),
    ("banAt", 5, 0, 50),
    ("forgetDays", 30, 1, 365),
    ("raidJoins", 10, 3, 500),
    ("raidSlow", 30, 5, 21600),
    ("raidMinutes", 15, 1, 1440),
];
const ID_LISTS: &[&str] = &["channels", "modRoles", "selfRoles"];
const ONE_ID: &[&str] = &["logChannel", "welcomeChannel", "verifyRole"];
const WELCOME: &str = "Welcome {user}! Please read the rules, then press I agree.";

fn lines(v: Option<&Value>) -> Vec<String> {
    let text = match v {
        Some(Value::Array(a)) => a.iter().map(|x| js::string(Some(x))).collect::<Vec<_>>().join("\n"),
        v => js::string_or_empty(v),
    };
    let mut out: Vec<String> = Vec::new();
    for x in text.split(['\n', ',']).map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()) {
        let x = js::slice(&x, 60);
        if !out.contains(&x) && out.len() < 200 {
            out.push(x);
        }
    }
    out
}

/// "https://Example.com/page" as the bare host, when it is one.
fn host_only(x: &str) -> Option<String> {
    let h = x.strip_prefix("https://").or_else(|| x.strip_prefix("http://")).unwrap_or(x).split('/').next().unwrap_or("");
    let end = h.rsplit_once('.')?;
    (!end.0.is_empty() && end.1.len() >= 2 && end.1.bytes().all(|c| c.is_ascii_lowercase()) && h.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.' || c == b'-')).then(|| h.to_string())
}

fn prefix_ok(p: &str) -> bool {
    (1..=2).contains(&p.len()) && p.bytes().all(|c| b"!?.$%&+=~>-".contains(&c))
}

/// modSettings: every setting, cleaned, with its default.
pub fn settings(cfg: &Value) -> Value {
    let d = cfg.pointer("/discord/mod").cloned().unwrap_or(Value::Null);
    let mut o = json!({});
    for (k, on) in SWITCHES {
        o[*k] = json!(d[*k].as_bool().unwrap_or(*on));
    }
    for (k, def, lo, hi) in NUMS {
        o[*k] = json!(whole(d.get(*k)).unwrap_or(*def).clamp(*lo, *hi));
    }
    for k in ID_LISTS {
        o[*k] = json!(id_list(d.get(*k)));
    }
    for k in ONE_ID {
        o[*k] = json!(Some(str_of(&d[*k])).filter(|x| is_id(x)).unwrap_or_default());
    }
    o["words"] = json!(lines(d.get("words")));
    o["links"] = json!(lines(d.get("links")).iter().filter_map(|x| host_only(x)).collect::<Vec<_>>());
    o["welcomeText"] = json!(d["welcomeText"].as_str().map(str::trim).filter(|t| !t.is_empty()).map_or(WELCOME.to_string(), |t| plain(t, 500)));
    o["rules"] = json!(plain(&str_of(&d["rules"]), 1500));
    o["prefix"] = json!(Some(str_of(&d["prefix"]).trim().to_string()).filter(|p| prefix_ok(p)).unwrap_or_else(|| "!".into()));
    o
}

fn whole(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_f64().map(|f| f.round() as i64),
        Value::String(s) if !s.trim().is_empty() => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.round() as i64),
        _ => None,
    }
}

/// cleanModPatch: only these keys, only these types.
pub fn clean_patch(b: &Value) -> Value {
    let mut o = json!({});
    for (k, _) in SWITCHES {
        if let Some(v) = b.get(*k) {
            o[*k] = json!(*v == true);
        }
    }
    for (k, _, lo, hi) in NUMS {
        if let Some(n) = whole(b.get(*k)) {
            o[*k] = json!(n.clamp(*lo, *hi));
        }
    }
    for k in ID_LISTS.iter().filter(|k| b.get(**k).is_some()) {
        o[*k] = json!(id_list(b.get(*k)));
    }
    for k in ONE_ID.iter().filter(|k| b.get(**k).is_some()) {
        o[*k] = json!(Some(str_of(&b[*k]).trim().to_string()).filter(|x| is_id(x)).unwrap_or_default());
    }
    for k in ["words", "links"] {
        if b.get(k).is_some() {
            o[k] = json!(lines(b.get(k)));
        }
    }
    for (k, n) in [("welcomeText", 500), ("rules", 1500)] {
        if b.get(k).is_some() {
            o[k] = json!(plain(&str_of(&b[k]), n));
        }
    }
    let p = str_of(&b["prefix"]).trim().to_string();
    if prefix_ok(&p) {
        o["prefix"] = json!(p);
    }
    o
}

// ---------------------------------------------------------------- the rules: plain code

/// A rule broken: its name, and whether the message goes (or is only flagged).
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Hit {
    pub rule: &'static str,
    pub delete: bool,
}

const fn gone(rule: &'static str) -> Option<Hit> {
    Some(Hit { rule, delete: true })
}
const fn look(rule: &'static str) -> Option<Hit> {
    Some(Hit { rule, delete: false })
}

/// One spelling for every way of writing a word: lower case, no accents, 4 as a, 3 as e, only letters, and a doubled
/// letter counts once.
pub fn normal_word(w: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out = String::new();
    for c in w.nfkd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).flat_map(char::to_lowercase) {
        let c = match c {
            '0' => 'o',
            '1' | '!' | '|' => 'i',
            '3' => 'e',
            '4' | '@' => 'a',
            '5' | '$' => 's',
            '7' | '+' => 't',
            '8' => 'b',
            '9' => 'g',
            c => c,
        };
        if c.is_ascii_lowercase() && !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

fn known(list: &[&str], w: &str) -> bool {
    let h = crate::hash::sha256_hex(format!("bob-mod-v1:{w}").as_bytes());
    list.binary_search(&&h[..16]).is_ok()
}

/// The words of a message, with runs of single letters ("s p a m") joined up.
pub fn words_of(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut run = String::new();
    let end = |run: &mut String, out: &mut Vec<String>| {
        if run.len() > 2 {
            out.push(normal_word(run));
        }
        run.clear();
    };
    for t in text.split_whitespace() {
        let n = normal_word(t);
        if n.len() == 1 && t.chars().filter(|c| js::letter_or_digit(*c) || matches!(c, '@' | '$')).count() == 1 {
            run.push_str(&n);
            continue;
        }
        end(&mut run, &mut out);
        if !n.is_empty() {
            out.push(n);
        }
    }
    end(&mut run, &mut out);
    out
}

fn strs(v: &Value) -> Vec<&str> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}

pub fn word_hit(text: &str, s: &Value) -> Option<Hit> {
    let own: HashSet<String> = strs(&s["words"]).into_iter().map(normal_word).filter(|w| w.len() > 1).collect();
    let slurs = s["slurs"] == true;
    for w in words_of(text) {
        if own.contains(&w) {
            return gone("blocked word");
        }
        if slurs && known(slur_hashes::DELETE, &w) {
            return gone("slur");
        }
        if slurs && known(slur_hashes::FLAG, &w) {
            return look("a word that may be a slur");
        }
    }
    // Hidden inside other letters: only words of 5 letters or more, and only flagged, since a harmless word can hold
    // one by chance.
    let all = normal_word(text);
    if (5..=600).contains(&all.len()) {
        if own.iter().any(|w| w.len() >= 5 && all.contains(w.as_str())) {
            return look("a blocked word inside other letters");
        }
        if slurs && (5..=9).any(|n| (0..(all.len() + 1).saturating_sub(n)).any(|i| known(slur_hashes::DELETE, &all[i..i + n]))) {
            return look("a slur inside other letters");
        }
    }
    None
}

static LINK: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)\bhttps?://([^\s/<>"'?#]+)"#).unwrap());
static OFFICIAL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(^|\.)(discord\.com|discord\.gg|discordapp\.com|discordapp\.net|discord\.media|discord\.new|discord\.gift|discordstatus\.com|discord\.dev|steampowered\.com|steamcommunity\.com|steamstatic\.com|steamgames\.com|steam\.tv)$").unwrap()
});
static BAIT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)\b(free\s+nitro|nitro\s+(?:gift|giveaway|for\s+free|generator)|steam\s+(?:gift|giveaway)|free\s+(?:skins?|robux|v-?bucks)|claim\s+(?:your|the)\s+(?:prize|reward|gift|nitro)|airdrop|crypto\s+giveaway|double\s+your\s+(?:crypto|btc|eth))\b").unwrap()
});
static INVITE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\b(?:discord(?:app)?\.com/invite|discord\.gg)/[\w-]+").unwrap());
static LOOKS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"discord|dicsord|discrod|disocrd|nitro|steamcommunity|steampowered|steamcomunity|stearn").unwrap());
static EVERYONE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"@(everyone|here)\b").unwrap());

/// The hosts a text links to.
pub fn hosts_of(text: &str) -> Vec<String> {
    LINK.captures_iter(text)
        .map(|c| {
            let h = c[1].to_lowercase();
            let h = h.split_once('@').map_or(h.as_str(), |p| p.1);
            let h = h.rsplit_once(':').filter(|p| !p.1.is_empty() && p.1.bytes().all(|c| c.is_ascii_digit())).map_or(h, |p| p.0);
            h.strip_suffix('.').unwrap_or(h).to_string()
        })
        .collect()
}

/// Links. Discord's and Steam's own addresses are fine; look-alikes of them are scams.
pub fn link_hit(text: &str, s: &Value, new_member: bool) -> Option<Hit> {
    let hosts = hosts_of(text);
    let invite = INVITE.is_match(text);
    if hosts.is_empty() && !invite {
        return None;
    }
    let scam = s["scamLinks"] == true;
    let letters = |h: &str| h.chars().filter(char::is_ascii_lowercase).collect::<String>();
    for h in &hosts {
        if strs(&s["links"]).iter().any(|d| h == d || h.strip_suffix(d).is_some_and(|r| r.ends_with('.'))) {
            return gone("blocked link");
        }
        if !scam || OFFICIAL.is_match(h) {
            continue;
        }
        // What a host looks like with its look-alike letters undone.
        let l = letters(&h.replace('0', "o").replace(['1', 'l', '|'], "i").replace("rn", "m").replace("vv", "w").replace("cl", "d").replace('3', "e"));
        let bare = letters(h);
        if LOOKS.is_match(&l) || bare.contains("discord") || bare.contains("steam") {
            return gone("scam link (looks like Discord or Steam)");
        }
        if h.starts_with("xn--") || h.contains(".xn--") {
            return look("a link with disguised letters");
        }
        if h.parse::<std::net::Ipv4Addr>().is_ok() {
            return look("a link to a bare address");
        }
    }
    if scam && !hosts.is_empty() && BAIT.is_match(text) {
        return gone("scam link (free-gift bait)");
    }
    if scam && !hosts.is_empty() && EVERYONE.is_match(text) {
        return gone("scam link (@everyone with a link)");
    }
    if s["invites"] == true && invite {
        return gone("invite to another server");
    }
    if scam && new_member && hosts.iter().any(|h| !OFFICIAL.is_match(h)) {
        return look("a link from someone who joined minutes ago");
    }
    None
}

pub fn mention_count(m: &Value) -> i64 {
    static RX: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"<@[!&]?\d+>").unwrap());
    let text = m["content"].as_str().unwrap_or("");
    let mut ids: HashSet<String> = m["mentions"].as_array().into_iter().flatten().map(|u| str_of(&u["id"])).collect();
    ids.extend(m["mention_roles"].as_array().into_iter().flatten().map(str_of));
    ids.remove("");
    let there: HashSet<&str> = RX.find_iter(text).map(|x| x.as_str()).collect();
    ids.len().max(there.len()) as i64 + if EVERYONE.is_match(text) { 3 } else { 0 }
}

/// "10m", "2h", "1d", "30" (minutes) as minutes, or 0.
pub fn minutes_of(s: &str) -> i64 {
    static RX: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)^(\d{1,5})\s*(s|sec|m|min|h|hr|d|day|w)?s?$").unwrap());
    let Some(c) = RX.captures(s.trim()) else { return 0 };
    let n: f64 = c[1].parse().unwrap_or(0.0);
    let per = match c.get(2).map_or("m".into(), |x| x.as_str().to_lowercase()).as_str() {
        "s" | "sec" => 1.0 / 60.0,
        "h" | "hr" => 60.0,
        "d" | "day" => 1440.0,
        "w" => 10080.0,
        _ => 1.0,
    };
    ((n * per).round() as i64).clamp(1, MAX_TIMEOUT_MIN)
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Step {
    Warn,
    Timeout(i64),
    Kick,
    Ban,
}

/// What a person's `count`th warning brings.
pub fn ladder(count: i64, s: &Value) -> Step {
    let n = |k: &str| s[k].as_i64().unwrap_or(0);
    let at = |k: &str| n(k) > 0 && count >= n(k);
    if at("banAt") {
        return Step::Ban;
    }
    if at("kickAt") {
        return Step::Kick;
    }
    if at("warnTimeout") {
        return Step::Timeout((n("timeoutMinutes") << (count - n("warnTimeout")).min(16)).min(MAX_TIMEOUT_MIN));
    }
    Step::Warn
}

fn next_step(count: i64, s: &Value) -> String {
    let next = [("timeout", "warnTimeout"), ("kick", "kickAt"), ("ban", "banAt")].iter().map(|(k, a)| (*k, s[*a].as_i64().unwrap_or(0))).filter(|x| x.1 > count).min_by_key(|x| x.1);
    next.map_or(String::new(), |(k, n)| format!(" Warning {count} of {n} before a {k}."))
}

pub fn span(min: i64) -> String {
    let r = |per: i64| (min as f64 / per as f64).round() as i64;
    if min >= 1440 {
        format!("{} day{}", r(1440), if min >= 2880 { "s" } else { "" })
    } else if min >= 60 {
        format!("{} hour{}", r(60), if min >= 120 { "s" } else { "" })
    } else {
        format!("{min} minute{}", if min == 1 { "" } else { "s" })
    }
}

// ---------------------------------------------------------------- what is remembered

struct Said {
    at: i64,
    text: String,
    channel: String,
    id: String,
}

#[derive(Default, Clone)]
struct Guild {
    owner: String,
    name: String,
    /// role id -> name, permissions
    roles: HashMap<String, (String, u64)>,
    /// When its roles couldn't be read: not asked again before this.
    stale: i64,
}

pub struct State {
    /// The record kept on disk: { warnings, pending, flags, log, lockdowns }.
    kept: Value,
    guilds: HashMap<String, Guild>,
    recent: HashMap<String, VecDeque<Said>>,
    joins: HashMap<String, Vec<i64>>,
    /// A flood gets one warning, not ten.
    warned_at: HashMap<String, i64>,
    /// A model's look at a flag: job id -> flag id, its words.
    reviews: HashMap<String, (String, Reply)>,
}

impl State {
    pub fn open(file: Option<&Path>) -> State {
        let mut kept = json!({ "warnings": {}, "pending": [], "flags": [], "log": [], "lockdowns": {} });
        if let Some(j) = file.and_then(js::read_json) {
            for (k, v) in kept.as_object_mut().unwrap() {
                if j[k.as_str()].is_object() == v.is_object() && j[k.as_str()].is_array() == v.is_array() {
                    *v = j[k.as_str()].clone();
                }
            }
        }
        State { kept, guilds: HashMap::new(), recent: HashMap::new(), joins: HashMap::new(), warned_at: HashMap::new(), reviews: HashMap::new() }
    }

    fn list(&self, k: &str, state: &str) -> Vec<Value> {
        self.kept[k].as_array().into_iter().flatten().filter(|p| p["state"] == state).cloned().collect()
    }

    fn push(&mut self, k: &str, v: Value, keep: usize) {
        let a = self.kept[k].as_array_mut().expect("a list");
        a.push(v);
        let over = a.len().saturating_sub(keep);
        a.drain(..over);
    }

    /// Takes the one with this id out of `from`: its copy as it now stands, or why not.
    fn claim(&mut self, k: &str, id: &str, from: &str, to: &str, now: i64) -> Result<Value, String> {
        let p = self.kept[k].as_array_mut().into_iter().flatten().find(|p| p["id"] == id).ok_or("not found")?;
        if p["state"] != from {
            return Err(format!("already {}", p["state"].as_str().unwrap_or("answered")));
        }
        p["state"] = json!(to);
        p["answeredAt"] = json!(now);
        Ok(p.clone())
    }
}

/// The person an action is about, and why.
#[derive(Clone, Default)]
struct Case {
    guild: String,
    channel: String,
    user: String,
    name: String,
    why: String,
    by: String,
}

impl Case {
    fn of(v: &Value, by: &str) -> Case {
        Case { guild: str_of(&v["guildId"]), channel: str_of(&v["channelId"]), user: str_of(&v["userId"]), name: str_of(&v["name"]), why: str_of(&v["why"]), by: by.into() }
    }
}

/// What became of a kick or ban.
enum Outcome {
    Done,
    Waits(String),
    Failed(String),
}

fn cap(kind: &str) -> &'static str {
    if kind == "ban" {
        "Ban"
    } else {
        "Kick"
    }
}
fn past(kind: &str) -> &'static str {
    if kind == "ban" {
        "Banned"
    } else {
        "Kicked"
    }
}

fn roles_of(m: &Value) -> Vec<String> {
    m["member"]["roles"].as_array().into_iter().flatten().map(str_of).collect()
}

/// allowed_mentions that ping no one.
fn nobody() -> Value {
    json!({ "parse": [] })
}

impl Discord {
    fn rules(&self) -> Value {
        settings(&self.host.cfg())
    }

    fn order_on(&self, s: &Value) -> bool {
        self.settings().enabled && s["enabled"] == true
    }

    pub(super) fn order_intents(&self) -> u64 {
        let s = self.rules();
        if s["enabled"] == true && (s["welcome"] == true || s["raid"] == true) {
            MEMBERS_INTENT
        } else {
            0
        }
    }

    fn keep_record(&self, st: &State) {
        let Some(f) = &self.order_file else { return };
        if let Err(e) = crate::mesh::write_config(f, &st.kept) {
            self.log(&format!("couldn't save the moderation record: {}", e.kind()));
        }
    }

    /// The moderation log: here, in the logbook, and in the log channel if one is picked.
    fn note(self: &Arc<Self>, what: &str, c: &Case) {
        let why = plain(&c.why, 200);
        {
            let mut st = self.order.lock().unwrap();
            st.push("log", json!({ "at": self.host.now(), "what": what, "guildId": c.guild, "userId": c.user, "name": c.name, "why": why, "by": c.by }), KEEP_LOG);
            self.keep_record(&st);
            self.host.emit(json!({ "type": "discord-mod", "waiting": st.list("pending", "waiting").len(), "flags": st.list("flags", "open").len() }));
        }
        let by = if c.by == APP { String::new() } else { format!(", by {}", c.by) };
        self.log(&format!("moderation: {what}{}{}{by}", if c.name.is_empty() { String::new() } else { format!(" {}", c.name) }, if why.is_empty() { String::new() } else { format!(" ({why})") }));
        let ch = str_of(&self.rules()["logChannel"]);
        if ch.is_empty() || !self.running() {
            return;
        }
        let who = if c.user.is_empty() { String::new() } else { format!(" <@{}> ({})", c.user, if c.name.is_empty() { &c.user } else { &c.name }) };
        let text = plain(&format!("{what}{who}{}{}", if why.is_empty() { String::new() } else { format!(": {why}") }, if by.is_empty() { by } else { format!(" (by {})", c.by) }), 1900);
        let me = self.clone();
        self.host.queue(
            OUT,
            Duration::ZERO,
            Box::new(move || {
                let _ = me.post_json(&format!("/channels/{ch}/messages"), json!({ "content": text, "allowed_mentions": nobody() }));
            }),
        );
    }

    // ------------------------------------------------------------ who is who

    pub(super) fn order_guild(self: &Arc<Self>, d: &Value) {
        let id = str_of(&d["id"]);
        if id.is_empty() {
            return;
        }
        let roles = d["roles"].as_array().into_iter().flatten().map(|r| (str_of(&r["id"]), (str_of(&r["name"]), str_of(&r["permissions"]).parse().unwrap_or(0)))).collect();
        {
            let mut st = self.order.lock().unwrap();
            let g = st.guilds.entry(id).or_default();
            g.roles = roles;
            if let Some(n) = d["name"].as_str() {
                g.name = plain(n, 60);
            }
            if js::truthy(d.get("owner_id")) {
                g.owner = str_of(&d["owner_id"]);
            }
        }
        // A slow mode that should have ended while the app was closed ends now.
        let me = self.clone();
        self.host.queue(OUT, Duration::ZERO, Box::new(move || me.lift_lockdowns()));
    }

    fn guild_of(self: &Arc<Self>, id: &str) -> Guild {
        let g = self.order.lock().unwrap().guilds.get(id).cloned().unwrap_or_default();
        if !g.roles.is_empty() || g.stale > self.host.now() {
            return g;
        }
        if let Ok(roles) = self.rest("GET", &format!("/guilds/{id}/roles"), None, With::default()) {
            self.order_guild(&json!({ "id": id, "roles": roles }));
        }
        let mut st = self.order.lock().unwrap();
        let g = st.guilds.entry(id.into()).or_default();
        if g.roles.is_empty() {
            g.stale = self.host.now() + 600_000; // asked again in 10 minutes, not on every message
        }
        g.clone()
    }

    fn is_mod(self: &Arc<Self>, guild: &str, user: &str, roles: &[String]) -> bool {
        if user.is_empty() {
            return false;
        }
        if self.settings().owner.as_deref() == Some(user) {
            return true;
        }
        let g = self.guild_of(guild);
        let s = self.rules();
        let picked = strs(&s["modRoles"]);
        g.owner == user || roles.iter().any(|r| picked.contains(&r.as_str()) || g.roles.get(r).is_some_and(|x| x.1 & MOD_PERMS != 0))
    }

    // ------------------------------------------------------------ a message on the server

    /// True: dealt with here (deleted, or a command), so nothing else reads it.
    pub(super) fn order_message(self: &Arc<Self>, m: &Value) -> bool {
        let s = self.rules();
        if !self.order_on(&s) {
            return false;
        }
        let (guild, channel, who, id) = (str_of(&m["guild_id"]), str_of(&m["channel_id"]), str_of(&m["author"]["id"]), str_of(&m["id"]));
        let text = str_of(&m["content"]);
        self.lift_lockdowns();
        let prefix = s["prefix"].as_str().unwrap_or("!");
        if text.strip_prefix(prefix).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphabetic())) && self.command(m, &s) {
            return true;
        }
        let watched = strs(&s["channels"]);
        if !(watched.is_empty() || watched.contains(&channel.as_str())) || self.is_mod(&guild, &who, &roles_of(m)) {
            return false;
        }
        let (key, now) = (format!("{guild}:{who}"), self.host.now());
        let norm = text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
        let (fast, again, before) = {
            let mut st = self.order.lock().unwrap();
            if st.recent.len() > 5000 {
                st.recent.retain(|_, v| v.back().is_some_and(|x| now - x.at < DUPE_WINDOW));
            }
            let mine = st.recent.entry(key.clone()).or_default();
            mine.retain(|x| now - x.at < DUPE_WINDOW);
            mine.push_back(Said { at: now, text: norm.clone(), channel: channel.clone(), id: id.clone() });
            while mine.len() > 30 {
                mine.pop_front();
            }
            let fast: Vec<_> = mine.iter().filter(|x| now - x.at < FLOOD_WINDOW).collect();
            let before: Vec<(String, String)> = fast.iter().filter(|x| x.id != id).map(|x| (x.channel.clone(), x.id.clone())).collect();
            (fast.len() as i64, mine.iter().filter(|x| x.text == norm).count() as i64, before)
        };
        let n = |k: &str| s[k].as_i64().unwrap_or(i64::MAX);
        let flood = s["spam"] == true && fast >= n("floodCount");
        let no_files = m["attachments"].as_array().is_none_or(Vec::is_empty);
        let hit = if flood {
            gone("spam (too many messages too fast)")
        } else if s["spam"] == true && !norm.is_empty() && no_files && again >= n("dupeCount") {
            gone("spam (the same message again and again)")
        } else if s["spam"] == true && mention_count(m) >= n("mentionCount") {
            gone("spam (too many mentions)")
        } else {
            let joined = crate::releases::iso_ms(m["member"]["joined_at"].as_str().unwrap_or(""));
            link_hit(&text, &s, joined.is_finite() && now - (joined as i64) < NEW_MEMBER_MS).or_else(|| word_hit(&text, &s))
        };
        let Some(hit) = hit else { return false };
        let c = Case { guild, channel: channel.clone(), user: who, name: name_of(m), why: hit.rule.into(), by: APP.into() };
        if !hit.delete {
            self.flag(&c, &id, &text);
            return false;
        }
        self.remove(&channel, &id, hit.rule);
        if flood {
            before.iter().for_each(|(ch, id)| self.remove(ch, id, ""));
        }
        let warn = {
            let mut st = self.order.lock().unwrap();
            st.warned_at.retain(|_, t| now - *t <= FLOOD_WINDOW * 3);
            !st.warned_at.contains_key(&key) && st.warned_at.insert(key, now).is_none()
        };
        if warn {
            self.warn(&c);
        }
        true
    }

    fn remove(&self, channel: &str, message: &str, why: &str) {
        let reason = if why.is_empty() { "Moderation rule" } else { why };
        if let Err(e) = self.rest("DELETE", &format!("/channels/{channel}/messages/{message}"), None, With { reason, ..With::default() }) {
            self.log(&format!("couldn't delete a message ({e}). The bot needs the Manage Messages permission."));
        }
    }

    /// A notice in the channel that pings only that person, and tidies itself away.
    fn notice(self: &Arc<Self>, channel: &str, user: &str, text: &str) {
        if !self.running() || channel.is_empty() {
            return;
        }
        let r = self.post_json(&format!("/channels/{channel}/messages"), json!({ "content": plain(&format!("<@{user}> {text}"), 1900), "allowed_mentions": { "users": [user] } }));
        let id = r.map(|v| str_of(&v["id"])).unwrap_or_default();
        if !id.is_empty() {
            let (me, route) = (self.clone(), format!("/channels/{channel}/messages/{id}"));
            self.host.queue(
                OUT,
                Duration::from_millis(NOTICE_MS),
                Box::new(move || {
                    let _ = me.rest("DELETE", &route, None, With::default());
                }),
            );
        }
    }

    /// This person's warnings that still count, `more` added.
    fn warnings(&self, guild: &str, user: &str, more: bool) -> i64 {
        let days = self.rules()["forgetDays"].as_i64().unwrap_or(30);
        let (key, now) = (format!("{guild}:{user}"), self.host.now());
        let mut st = self.order.lock().unwrap();
        let mut list: Vec<i64> = st.kept["warnings"][key.as_str()].as_array().into_iter().flatten().filter_map(Value::as_i64).filter(|t| now - t < days * 86_400_000).collect();
        if more {
            list.push(now);
        }
        let all = st.kept["warnings"].as_object_mut().expect("an object");
        if list.is_empty() {
            all.shift_remove(&key);
        } else {
            all.insert(key, json!(list));
        }
        list.len() as i64
    }

    /// One more warning, and whatever the ladder says comes with it.
    fn warn(self: &Arc<Self>, c: &Case) {
        let s = self.rules();
        let n = self.warnings(&c.guild, &c.user, true);
        self.note(&format!("Warning {n}"), c);
        let next = next_step(n, &s);
        let numbered = Case { why: format!("warning {n}: {}", c.why), ..c.clone() };
        match ladder(n, &s) {
            Step::Warn => self.notice(&c.channel, &c.user, &format!("that broke a server rule ({}), so it was removed.{next}", c.why)),
            Step::Timeout(min) => {
                self.timeout(&numbered, min, false);
                self.notice(&c.channel, &c.user, &format!("that broke a server rule ({}). Timeout for {}.{next}", c.why, span(min)));
            }
            Step::Kick => drop(self.ask_owner("kick", &numbered, false)),
            Step::Ban => drop(self.ask_owner("ban", &numbered, false)),
        }
    }

    /// A timeout of `min` minutes; 0 lifts it.
    fn timeout(self: &Arc<Self>, c: &Case, min: i64, quiet: bool) -> bool {
        let until = (min > 0).then(|| js::iso_time((self.host.now() + min * 60_000) as f64));
        match self.rest("PATCH", &format!("/guilds/{}/members/{}", c.guild, c.user), Some(&json!({ "communication_disabled_until": until })), With { reason: &c.why, ..With::default() }) {
            Ok(_) => {
                if !quiet {
                    self.note(&if min > 0 { format!("Timeout {}", span(min)) } else { "Timeout lifted".into() }, c);
                }
                true
            }
            Err(e) => {
                self.note("Couldn't time out", &Case { why: format!("{e}. The bot needs the Timeout Members permission, and a role above theirs."), ..c.clone() });
                false
            }
        }
    }

    /// A kick or ban: at once when it needs no OK (or the owner asked for it); otherwise it waits, and the person sits
    /// in a timeout meanwhile.
    fn ask_owner(self: &Arc<Self>, kind: &str, c: &Case, approved: bool) -> Outcome {
        let s = self.rules();
        if approved || s["needOk"] != true {
            return self.act(kind, c);
        }
        let id: String = self.host.random(3).iter().map(|b| format!("{b:02x}")).collect();
        {
            let mut st = self.order.lock().unwrap();
            if let Some(p) = st.list("pending", "waiting").iter().find(|p| p["kind"] == kind && p["guildId"] == c.guild && p["userId"] == c.user) {
                return Outcome::Waits(str_of(&p["id"]));
            }
            st.push("pending", json!({ "id": id, "kind": kind, "guildId": c.guild, "userId": c.user, "name": c.name, "why": plain(&c.why, 200), "by": c.by, "at": self.host.now(), "state": "waiting" }), KEEP_PENDING);
        }
        self.timeout(&Case { why: format!("holding while the owner decides on a {kind}"), ..c.clone() }, HOLD_MIN, true);
        self.note(&format!("{} waiting for your OK ({id})", cap(kind)), c);
        self.notice(&c.channel, &c.user, &format!("that's one too many ({}). You're in a timeout while the server owner decides.", c.why));
        let b = self.settings();
        if b.dm && b.owner.is_some() {
            let text = format!("{} {} ({})? {}. They're in a one-hour timeout meanwhile.", cap(kind), c.name, c.user, plain(&c.why, 200));
            if b.dm_approve {
                let keys = json!([{ "type": 1, "components": [{ "type": 2, "style": 4, "label": cap(kind), "custom_id": format!("mod:{id}:1") }, { "type": 2, "style": 2, "label": "Leave it", "custom_id": format!("mod:{id}:0") }] }]);
                self.dm(&text, Some(keys));
            } else {
                let p = s["prefix"].as_str().unwrap_or("!");
                self.dm(&format!("{text}\nAnswer in Settings on your computer, or type {p}ok {id} or {p}no {id} on the server."), None);
            }
        }
        Outcome::Waits(id)
    }

    fn act(self: &Arc<Self>, kind: &str, c: &Case) -> Outcome {
        let w = With { reason: &c.why, ..With::default() };
        let r = if kind == "ban" {
            self.rest("PUT", &format!("/guilds/{}/bans/{}", c.guild, c.user), Some(&json!({ "delete_message_seconds": 3600 })), w)
        } else {
            self.rest("DELETE", &format!("/guilds/{}/members/{}", c.guild, c.user), None, w)
        };
        match r {
            Ok(_) => {
                self.note(past(kind), c);
                Outcome::Done
            }
            Err(e) => {
                self.note(&format!("Couldn't {kind}"), &Case { why: format!("{e}. The bot needs the {} Members permission, and a role above theirs.", cap(kind)), ..c.clone() });
                Outcome::Failed(e)
            }
        }
    }

    /// The owner's answer to a kick or ban: from Settings, DM buttons, the chat's tool, or !ok and !no on the server.
    pub fn order_answer(self: &Arc<Self>, id: &str, ok: bool, by: &str) -> Result<(), String> {
        let p = {
            let mut st = self.order.lock().unwrap();
            let p = st.claim("pending", id, "waiting", if ok { "done" } else { "declined" }, self.host.now())?;
            self.keep_record(&st);
            p
        };
        let (kind, c) = (str_of(&p["kind"]), Case::of(&p, by));
        if ok {
            return match self.act(&kind, &c) {
                Outcome::Failed(e) => Err(e),
                _ => Ok(()),
            };
        }
        self.timeout(&Case { why: "the owner said leave it".into(), ..c.clone() }, 0, true);
        self.note(&format!("{} declined, timeout lifted", cap(&kind)), &Case { why: String::new(), ..c });
        Ok(())
    }

    // ------------------------------------------------------------ flags: unclear cases, for the owner

    fn flag(self: &Arc<Self>, c: &Case, message: &str, text: &str) {
        let f = {
            let mut st = self.order.lock().unwrap();
            if !message.is_empty() && st.kept["flags"].as_array().into_iter().flatten().any(|f| f["messageId"] == message && f["why"] == c.why) {
                return;
            }
            let id: String = self.host.random(3).iter().map(|b| format!("{b:02x}")).collect();
            let f = json!({ "id": id, "at": self.host.now(), "guildId": c.guild, "channelId": c.channel, "messageId": message, "userId": c.user, "name": c.name, "text": plain(text, 300), "why": c.why, "by": c.by, "state": "open", "brain": "" });
            st.push("flags", f.clone(), KEEP_FLAGS);
            f
        };
        self.note(&format!("Flagged for a look ({})", str_of(&f["id"])), c);
        if self.rules()["askBrain"] == true {
            self.review(&f);
        }
    }

    /// Remove deletes the message and warns; Fine closes the flag.
    pub fn order_settle(self: &Arc<Self>, id: &str, remove: bool, by: &str) -> Result<(), String> {
        let f = {
            let mut st = self.order.lock().unwrap();
            let f = st.claim("flags", id, "open", if remove { "removed" } else { "fine" }, self.host.now())?;
            self.keep_record(&st);
            f
        };
        let c = Case::of(&f, by);
        if !remove {
            self.note(&format!("Flag {id} looked at: fine"), &Case { why: String::new(), ..c });
            return Ok(());
        }
        let message = str_of(&f["messageId"]);
        if !c.channel.is_empty() && !message.is_empty() {
            self.remove(&c.channel, &message, &c.why);
        }
        if !c.user.is_empty() {
            self.warn(&c);
        }
        Ok(())
    }

    /// One short job with no tools, as shut in as any from Discord. The model can only say remove (delete and warn),
    /// fine, or leave it for the owner.
    fn review(&self, f: &Value) {
        let s = self.rules();
        let rules = s["rules"].as_str().filter(|r| !r.is_empty()).map(|r| format!("The server's rules: {r}\n")).unwrap_or_default();
        let ask = format!(
            "You help moderate a Discord server. {rules}A message was flagged because of {}.\nThe message: \"\"\"{}\"\"\"\nAnswer with one word first, REMOVE, FINE or OWNER (when unsure), then one short reason.",
            str_of(&f["why"]),
            str_of(&f["text"]).replace("\"\"\"", "\"")
        );
        // Held while the job is made, so its first event finds it here.
        let mut st = self.order.lock().unwrap();
        let r = self.host.guest(REVIEW_SESSION, &ask, &json!({ "from": "Discord", "public": true, "tools": [] }));
        if let Some(j) = r.job {
            st.reviews.insert(j, (str_of(&f["id"]), Reply::default()));
        }
    }

    pub(super) fn order_review_event(self: &Arc<Self>, ev: &Value) {
        let id = ev["turnId"].as_str().unwrap_or("");
        let kind = ev["type"].as_str().unwrap_or("");
        let (flag, reply) = {
            let mut st = self.order.lock().unwrap();
            let Some(r) = st.reviews.get_mut(id) else { return };
            match kind {
                "token" => return r.1.token(ev),
                "final" => return r.1.picked(ev),
                "approval" => {}
                "done" | "error" => {}
                _ => return,
            }
            if kind == "approval" {
                drop(st);
                self.host.approve(&js::string(ev.get("id")), false);
                return;
            }
            st.reviews.remove(id).expect("just seen")
        };
        let said = crate::lab_quiz::strip_think(&reply.whole());
        let said = plain(said.trim(), 300);
        let case = {
            let mut st = self.order.lock().unwrap();
            let Some(f) = st.kept["flags"].as_array_mut().into_iter().flatten().find(|f| f["id"] == flag.as_str() && f["state"] == "open") else { return };
            f["brain"] = json!(said);
            let c = Case::of(f, APP);
            self.keep_record(&st);
            c
        };
        let word: String = said.trim_start_matches(|c: char| !c.is_alphanumeric()).chars().take_while(char::is_ascii_alphabetic).collect::<String>().to_uppercase();
        let _ = match word.as_str() {
            "REMOVE" => self.order_settle(&flag, true, "the model"),
            "FINE" => self.order_settle(&flag, false, "the model"),
            _ => {
                self.note(&format!("Flag {flag}: the model left it for you"), &Case { why: said, ..case });
                Ok(())
            }
        };
    }

    // ------------------------------------------------------------ new members: raid guard and welcome

    pub(super) fn order_joined(self: &Arc<Self>, d: &Value) {
        let s = self.rules();
        let (guild, user) = (str_of(&d["guild_id"]), str_of(&d["user"]["id"]));
        if !self.order_on(&s) || guild.is_empty() || d["user"]["bot"] == true {
            return;
        }
        let now = self.host.now();
        let locked = |me: &Self| me.order.lock().unwrap().kept["lockdowns"].get(&guild).is_some();
        if s["raid"] == true {
            let n = {
                let mut st = self.order.lock().unwrap();
                let list = st.joins.entry(guild.clone()).or_default();
                list.retain(|t| now - *t < RAID_WINDOW);
                list.push(now);
                list.len() as i64
            };
            if n >= s["raidJoins"].as_i64().unwrap_or(10) && !locked(self) {
                self.lockdown(&guild, s["raidMinutes"].as_i64().unwrap_or(15), &format!("{n} people joined in a minute"), APP);
            }
        }
        let ch = str_of(&s["welcomeChannel"]);
        if s["welcome"] == true && !ch.is_empty() && !locked(self) {
            let text = str_of(&s["welcomeText"]).replace("{user}", &format!("<@{user}>")).replace("{name}", &name_of(d));
            let rules = s["rules"].as_str().filter(|r| !r.is_empty()).map(|r| format!("\n\n{r}")).unwrap_or_default();
            let mut b = json!({ "content": plain(&format!("{text}{rules}"), 1900), "allowed_mentions": { "users": [user] } });
            if js::truthy(s.get("verifyRole")) {
                b["components"] = json!([{ "type": 1, "components": [{ "type": 2, "style": 3, "label": "I agree", "custom_id": format!("verify:{guild}") }] }]);
            }
            if let Err(e) = self.post_json(&format!("/channels/{ch}/messages"), b) {
                self.log(&format!("couldn't post a welcome: {e}"));
            }
        }
    }

    /// Slow mode on every watched text channel, put back the way it was when it's over (`minutes` 0: when unlocked).
    fn lockdown(self: &Arc<Self>, guild: &str, minutes: i64, why: &str, by: &str) -> bool {
        let c = Case { guild: guild.into(), why: why.into(), by: by.into(), ..Case::default() };
        let all = match self.rest("GET", &format!("/guilds/{guild}/channels"), None, With::default()) {
            Ok(v) => v,
            Err(e) => {
                self.note("Couldn't start slow mode", &Case { why: e, ..c });
                return false;
            }
        };
        let s = self.rules();
        let (secs, watched) = (s["raidSlow"].as_i64().unwrap_or(30), strs(&s["channels"]));
        let mut was = Vec::new();
        for ch in all.as_array().into_iter().flatten() {
            let id = str_of(&ch["id"]);
            if !matches!(ch["type"].as_i64(), Some(0 | 5 | 15)) || !(watched.is_empty() || watched.contains(&id.as_str())) {
                continue;
            }
            if self.slow(&id, secs, why).is_ok() {
                was.push(json!({ "id": id, "was": ch["rate_limit_per_user"].as_i64().unwrap_or(0) }));
            }
        }
        let n = was.len();
        let until = if minutes > 0 { self.host.now() + minutes * 60_000 } else { 0 };
        self.order.lock().unwrap().kept["lockdowns"][guild] = json!({ "until": until, "channels": was, "why": why });
        let long = if minutes > 0 { format!(" for {}", span(minutes)) } else { String::new() };
        self.note(&format!("Raid guard: slow mode {secs} s on {n} channel{}{long}", if n == 1 { "" } else { "s" }), &c);
        if minutes > 0 {
            let me = self.clone();
            self.host.queue(OUT, Duration::from_millis(minutes as u64 * 60_000 + 1000), Box::new(move || me.lift_lockdowns()));
        }
        true
    }

    fn slow(&self, channel: &str, secs: i64, reason: &str) -> Result<Value, String> {
        self.rest("PATCH", &format!("/channels/{channel}"), Some(&json!({ "rate_limit_per_user": secs })), With { reason, ..With::default() })
    }

    fn unlock(self: &Arc<Self>, guild: &str, by: &str) -> bool {
        let Some(l) = self.order.lock().unwrap().kept["lockdowns"].as_object_mut().and_then(|o| o.shift_remove(guild)) else { return false };
        for c in l["channels"].as_array().into_iter().flatten() {
            let _ = self.slow(&str_of(&c["id"]), c["was"].as_i64().unwrap_or(0), "Raid guard over");
        }
        self.note("Raid guard over: slow mode back as it was", &Case { guild: guild.into(), by: by.into(), ..Case::default() });
        true
    }

    fn lift_lockdowns(self: &Arc<Self>) {
        let now = self.host.now();
        let over: Vec<String> = self.order.lock().unwrap().kept["lockdowns"].as_object().into_iter().flatten().filter(|(_, l)| l["until"].as_i64().is_some_and(|t| t > 0 && t <= now)).map(|(g, _)| g.clone()).collect();
        for g in over {
            self.unlock(&g, APP);
        }
    }

    // ------------------------------------------------------------ buttons: I agree, and Kick or Ban in the owner's DMs

    pub(super) fn order_button(self: &Arc<Self>, it: &Value) -> bool {
        let id = str_of(&it["data"]["custom_id"]);
        let who = presser(it);
        let reply = |t: &str| self.press_reply(it, 4, json!({ "content": t, "flags": 64 }));
        if let Some(guild) = id.strip_prefix("verify:") {
            let s = self.rules();
            let role = str_of(&s["verifyRole"]);
            if !self.order_on(&s) || role.is_empty() || !is_guild(guild) || str_of(&it["guild_id"]) != guild || !is_id(&who) {
                reply("That button is switched off.");
                return true;
            }
            match self.rest("PUT", &format!("/guilds/{guild}/members/{who}/roles/{role}"), None, With { reason: "Agreed to the rules", ..With::default() }) {
                Ok(_) => {
                    reply("Thanks! You're in.");
                    let name = if it["member"].is_object() { name_of(&it["member"]) } else { name_of(it) };
                    self.note("Agreed to the rules", &Case { guild: guild.into(), user: who, name, by: APP.into(), ..Case::default() });
                }
                Err(e) => {
                    reply("The role couldn't be given. A moderator will sort it out.");
                    self.log(&format!("couldn't give the welcome role: {e}. The bot needs the Manage Roles permission, and a role above it."));
                }
            }
            return true;
        }
        let Some((p, ok)) = id.strip_prefix("mod:").and_then(|r| r.split_once(':')) else { return false };
        let b = self.settings();
        if b.owner.as_deref() != Some(who.as_str()) || !b.dm_approve || !matches!(ok, "0" | "1") {
            reply("This isn't yours to answer.");
            return true;
        }
        let r = self.order_answer(p, ok == "1", "you, in Discord DMs");
        let was = js::slice(it["message"]["content"].as_str().unwrap_or(""), 1800);
        let end = match &r {
            Err(e) if e.starts_with("already") || e == "not found" => "Already answered.".to_string(),
            Err(e) => format!("It didn't work: {e}"),
            Ok(()) if ok == "1" => "Done.".into(),
            Ok(()) => "Left it.".into(),
        };
        self.press_reply(it, 7, json!({ "content": format!("{was}\n\n{end}"), "components": [] }));
        true
    }

    // ------------------------------------------------------------ commands

    fn command(self: &Arc<Self>, m: &Value, s: &Value) -> bool {
        let (guild, channel, who, mid) = (str_of(&m["guild_id"]), str_of(&m["channel_id"]), str_of(&m["author"]["id"]), str_of(&m["id"]));
        let p = s["prefix"].as_str().unwrap_or("!");
        let content = str_of(&m["content"]);
        let words: Vec<&str> = content.strip_prefix(p).unwrap_or("").split_whitespace().collect();
        let Some((cmd, rest)) = words.split_first() else { return false };
        let cmd = cmd.to_lowercase();
        let args = rest.join(" ");
        let say = |t: &str| {
            let _ = self.post_json(&format!("/channels/{channel}/messages"), json!({ "content": plain(t, 1900), "allowed_mentions": nobody(), "message_reference": { "message_id": mid, "fail_if_not_exists": false } }));
        };
        let first = rest.first().copied().unwrap_or("");
        let target: Option<(String, String)> = {
            let id = first.strip_prefix("<@").and_then(|r| r.strip_suffix('>')).map(|r| r.trim_start_matches('!')).unwrap_or(first);
            is_id(id).then(|| {
                let u = m["mentions"].as_array().into_iter().flatten().find(|u| str_of(&u["id"]) == id);
                (id.to_string(), u.map_or(id.to_string(), |u| name_of(&json!({ "author": u, "member": u["member"] }))))
            })
        };
        let why = |n: usize, or: &str| Some(js::slice(&rest.get(n..).unwrap_or(&[]).join(" "), 200)).filter(|w| !w.is_empty()).unwrap_or_else(|| or.into());
        let by = name_of(m);
        let case = |t: &(String, String), why: String| Case { guild: guild.clone(), channel: channel.clone(), user: t.0.clone(), name: t.1.clone(), why, by: by.clone() };

        // Anyone
        if cmd == "report" {
            if s["reports"] != true {
                return false;
            }
            let r = &m["referenced_message"];
            let about = target.clone().or_else(|| r.is_object().then(|| (str_of(&r["author"]["id"]), name_of(r))));
            let Some(t) = about else {
                say(&format!("Reply to the message with {p}report and why, or {p}report @someone why."));
                return true;
            };
            let reason = if target.is_some() { why(1, "no reason given") } else { why(0, "no reason given") };
            self.flag(&case(&t, format!("report: {reason}")), &str_of(&r["id"]), &if r.is_object() { str_of(&r["content"]) } else { args.clone() });
            self.remove(&channel, &mid, "Report taken");
            self.notice(&channel, &who, "thanks, the moderators have your report.");
            return true;
        }
        if cmd == "roles" || cmd == "role" {
            let own = strs(&s["selfRoles"]);
            if own.is_empty() {
                return false;
            }
            let g = self.guild_of(&guild);
            let mine: Vec<(String, String)> = own.iter().map(|id| (id.to_string(), g.roles.get(*id).map_or(id.to_string(), |r| r.0.clone()))).collect();
            if cmd == "roles" || args.is_empty() {
                say(&format!("Roles you can give yourself: {}. Type {p}role and a name to add it, again to take it off.", mine.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(", ")));
                return true;
            }
            let want = args.to_lowercase();
            let Some((id, name)) = mine.iter().find(|r| r.1.to_lowercase() == want.trim_start_matches('@')) else {
                say(&format!("That's not one of them. {p}roles lists them."));
                return true;
            };
            let has = roles_of(m).contains(id);
            say(&match self.rest(if has { "DELETE" } else { "PUT" }, &format!("/guilds/{guild}/members/{who}/roles/{id}"), None, With { reason: "Picked their own role", ..With::default() }) {
                Ok(_) if has => format!("Took off {name}."),
                Ok(_) => format!("Gave you {name}."),
                Err(_) => "That role couldn't be changed. The bot needs the Manage Roles permission, and a role above it.".into(),
            });
            return true;
        }

        const MOD_CMDS: &[&str] = &["warn", "warnings", "clearwarnings", "timeout", "untimeout", "kick", "ban", "slowmode", "lockdown", "unlock", "purge", "ok", "no", "modhelp"];
        if !MOD_CMDS.contains(&cmd.as_str()) || !self.is_mod(&guild, &who, &roles_of(m)) {
            return false; // not a moderator: as if it wasn't heard
        }
        let owner = self.settings().owner.as_deref() == Some(who.as_str());
        if matches!(cmd.as_str(), "warn" | "warnings" | "clearwarnings" | "timeout" | "untimeout" | "kick" | "ban") {
            let Some(t) = target else {
                say(&format!("Who? {p}{cmd} @someone{} why", if cmd == "timeout" { " 10m" } else { "" }));
                return true;
            };
            match cmd.as_str() {
                "warn" => self.warn(&case(&t, why(1, "a moderator's warning"))),
                "warnings" => {
                    let n = self.warnings(&guild, &t.0, false);
                    say(&format!("{}: {n} warning{} in the last {} days.", t.1, if n == 1 { "" } else { "s" }, s["forgetDays"]));
                }
                "clearwarnings" => {
                    self.order.lock().unwrap().kept["warnings"].as_object_mut().expect("an object").shift_remove(&format!("{guild}:{}", t.0));
                    self.note("Warnings cleared", &case(&t, String::new()));
                    say(&format!("Cleared {}'s warnings.", t.1));
                }
                "timeout" => {
                    let typed = rest.get(1).map_or(0, |x| minutes_of(x));
                    let min = if typed > 0 { typed } else { s["timeoutMinutes"].as_i64().unwrap_or(10) };
                    if self.timeout(&case(&t, why(if typed > 0 { 2 } else { 1 }, "a moderator's timeout")), min, false) {
                        say(&format!("{}: timeout for {}.", t.1, span(min)));
                    }
                }
                "untimeout" => {
                    if self.timeout(&case(&t, "lifted by a moderator".into()), 0, false) {
                        say(&format!("{} can talk again.", t.1));
                    }
                }
                kind => say(&match self.ask_owner(kind, &case(&t, why(1, &format!("a moderator's {kind}"))), owner) {
                    Outcome::Done => format!("{} {}.", past(kind), t.1),
                    Outcome::Waits(id) => format!("{} is in a timeout. The {kind} waits for the owner's OK ({id}).", t.1),
                    Outcome::Failed(e) => format!("It didn't work: {e}."),
                }),
            }
            return true;
        }
        let act = Case { guild: guild.clone(), by: by.clone(), ..Case::default() };
        match cmd.as_str() {
            "modhelp" => say(&format!(
                "{p}warn, {p}warnings, {p}clearwarnings, {p}timeout @someone 10m, {p}untimeout, {p}kick, {p}ban, {p}slowmode 30, {p}lockdown, {p}unlock, {p}purge 20{}. Anyone: {p}report{}.",
                if owner { format!(", {p}ok and {p}no for kicks and bans waiting") } else { String::new() },
                if strs(&s["selfRoles"]).is_empty() { String::new() } else { format!(", {p}roles") }
            )),
            "ok" | "no" if !owner => say("Only the owner answers those."),
            "ok" | "no" => say(&match self.order_answer(&first.to_lowercase(), cmd == "ok", "you, on the server") {
                Err(e) if e == "not found" => "No kick or ban waits with that code.".to_string(),
                Err(e) if e.starts_with("already") => format!("That one is {e}."),
                Err(e) => format!("It didn't work: {e}."),
                Ok(()) if cmd == "ok" => "Done.".into(),
                Ok(()) => "Left it.".into(),
            }),
            "slowmode" => {
                let secs = if first.is_empty() { 30 } else { first.parse::<i64>().unwrap_or(0).clamp(0, 21600) };
                if self.slow(&channel, secs, &format!("Slow mode by {by}")).is_err() {
                    say("It didn't work. The bot needs the Manage Channels permission.");
                } else if secs > 0 {
                    self.note(&format!("Slow mode {secs} s"), &act);
                    say(&format!("Slow mode: one message every {secs} s."));
                } else {
                    self.note("Slow mode off", &act);
                    say("Slow mode off.");
                }
            }
            "lockdown" => {
                if self.order.lock().unwrap().kept["lockdowns"].get(&guild).is_some() {
                    say(&format!("Already on. {p}unlock ends it."));
                    return true;
                }
                let min = minutes_of(first);
                say(&if self.lockdown(&guild, min, &why(usize::from(min > 0), "a moderator asked"), &by) { format!("Slow mode {} s on every watched channel. {p}unlock ends it.", s["raidSlow"]) } else { "It didn't work. The bot needs the Manage Channels permission.".into() });
            }
            "unlock" => say(if self.unlock(&guild, &by) { "Slow mode is back as it was." } else { "Nothing is locked down." }),
            _ => {
                let n = first.parse::<i64>().unwrap_or(0);
                if n <= 0 {
                    say(&format!("How many? {p}purge 20 (2 to 100)."));
                    return true;
                }
                match self.purge(&channel, &mid, n.clamp(2, 100), &by) {
                    Ok(gone) => {
                        self.remove(&channel, &mid, "");
                        self.note(&format!("Purged {gone} messages"), &act);
                    }
                    Err(_) => say("It didn't work. The bot needs the Manage Messages and Read Message History permissions."),
                }
            }
        }
        true
    }

    /// Deletes up to `n` messages before this one; Discord takes none older than 14 days this way.
    fn purge(&self, channel: &str, before: &str, n: i64, by: &str) -> Result<usize, String> {
        let list = self.rest("GET", &format!("/channels/{channel}/messages?limit={n}&before={before}"), None, With::default())?;
        let now = self.host.now();
        let fresh = |t: &str| {
            let t = crate::releases::iso_ms(t);
            t.is_finite() && now - (t as i64) < 13 * 86_400_000
        };
        let ids: Vec<String> = list.as_array().into_iter().flatten().filter(|x| fresh(x["timestamp"].as_str().unwrap_or(""))).map(|x| str_of(&x["id"])).collect();
        let reason = format!("Purge by {by}");
        match ids.len() {
            0 => {}
            1 => {
                self.rest("DELETE", &format!("/channels/{channel}/messages/{}", ids[0]), None, With { reason: &reason, ..With::default() })?;
            }
            _ => {
                self.rest("POST", &format!("/channels/{channel}/messages/bulk-delete"), Some(&json!({ "messages": ids })), With { reason: &reason, ..With::default() })?;
            }
        }
        Ok(ids.len())
    }

    /// The settings with what waits, what is flagged and the last actions.
    pub fn order_view(&self) -> Value {
        let mut v = self.rules();
        let st = self.order.lock().unwrap();
        let last = |l: Vec<Value>| l.into_iter().rev().take(25).collect::<Vec<_>>();
        v["waiting"] = json!(st.list("pending", "waiting"));
        v["flags"] = json!(last(st.list("flags", "open")));
        v["log"] = json!(last(st.kept["log"].as_array().cloned().unwrap_or_default()));
        v["lockdowns"] = json!(st.kept["lockdowns"].as_object().map_or(0, |o| o.len()));
        v
    }
}

fn is_guild(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

// ---------------------------------------------------------------- discord_mod, the tool in the owner's own chats

/// modTool. A kick, a ban or deleting a flagged message always shows an OK card, whatever else is set; jobs from
/// Discord never get this tool.
pub struct Tool(pub Arc<Discord>);

fn action_of(a: &Value) -> String {
    let x = Some(str_of(&a["action"]).trim().to_lowercase()).filter(|x| !x.is_empty()).unwrap_or_else(|| "status".into());
    match x.as_str() {
        "approve" | "yes" | "ok" | "accept" | "remove" => "allow",
        "decline" | "no" | "reject" | "fine" | "keep" => "deny",
        "list" | "show" | "check" => "status",
        "lock" | "slow mode" | "slowmode" => "lockdown",
        "unlockdown" => "unlock",
        _ => return x,
    }
    .into()
}

impl Tool {
    fn find(&self, a: &Value) -> (String, Option<Value>, Option<Value>) {
        let k = str_of(&a["id"]).trim().to_lowercase().trim_start_matches('#').to_string();
        let st = self.0.order.lock().unwrap();
        let one = |l: &str| st.kept[l].as_array().into_iter().flatten().find(|x| x["id"] == k.as_str()).cloned();
        let (p, f) = (one("pending"), one("flags"));
        (k, p, f)
    }

    fn server(&self, want: &str) -> Result<(String, String), String> {
        let st = self.0.order.lock().unwrap();
        let name = |id: &String, g: &Guild| if g.name.is_empty() { id.clone() } else { g.name.clone() };
        let mut all: Vec<(String, String)> = st.guilds.iter().map(|(id, g)| (id.clone(), name(id, g))).collect();
        all.sort();
        let names = all.iter().map(|g| g.1.as_str()).collect::<Vec<_>>().join(", ");
        let w = want.trim().to_lowercase();
        if !w.is_empty() {
            return all.iter().find(|g| g.0 == w || g.1.to_lowercase() == w).cloned().ok_or_else(|| format!("No server called \"{want}\". Servers: {}.", if names.is_empty() { "none yet" } else { &names }));
        }
        match all.len() {
            0 => Err("The Discord bot isn't connected to a server yet.".into()),
            1 => Ok(all.remove(0)),
            _ => Err(format!("Which server? Put one in server: {names}.")),
        }
    }
}

impl KeepOrder for Tool {
    fn card(&self, a: &Value) -> Option<String> {
        if action_of(a) != "allow" || !self.0.order_on(&self.0.rules()) {
            return None;
        }
        let (_, p, f) = self.find(a);
        if let Some(p) = p.filter(|p| p["state"] == "waiting") {
            return Some(format!("{} {} from the Discord server ({})", cap(&str_of(&p["kind"])), str_of(&p["name"]), str_of(&p["why"])));
        }
        f.filter(|f| f["state"] == "open").map(|f| format!("Delete {}'s flagged Discord message and warn them ({})", str_of(&f["name"]), str_of(&f["why"])))
    }

    fn run(&self, a: &Value) -> String {
        let d = &self.0;
        let s = d.rules();
        if !d.order_on(&s) {
            return "Keep order is off. It can be turned on in Settings, Connectors, Discord, Keep order.".into();
        }
        let act = action_of(a);
        match act.as_str() {
            "status" => {
                let st = d.order.lock().unwrap();
                let t = |v: &Value, k: &str| str_of(&v[k]);
                let (w, fl) = (st.list("pending", "waiting"), st.list("flags", "open"));
                let join = |l: Vec<String>| l.join("; ");
                let mut out = vec![if w.is_empty() { "No kick or ban waits.".to_string() } else { format!("Waiting for {{{{USER}}}}'s OK: {}.", join(w.iter().map(|p| format!("{} {} {} ({})", t(p, "id"), t(p, "kind"), t(p, "name"), t(p, "why"))).collect())) }];
                let quote = |f: &Value| Some(js::slice(&t(f, "text"), 80)).filter(|x| !x.is_empty()).map(|x| format!(", \"{x}\"")).unwrap_or_default();
                out.push(if fl.is_empty() { "Nothing flagged.".into() } else { format!("Flagged: {}.", join(fl[fl.len().saturating_sub(10)..].iter().map(|f| format!("{} {}: {}{}", t(f, "id"), t(f, "name"), t(f, "why"), quote(f))).collect())) });
                let log = st.kept["log"].as_array().cloned().unwrap_or_default();
                if !log.is_empty() {
                    let line = |l: &Value| format!("{} {}{}", js::iso_time(l["at"].as_f64().unwrap_or(0.0))[..16].replace('T', " "), t(l, "what"), Some(t(l, "name")).filter(|n| !n.is_empty()).map(|n| format!(" {n}")).unwrap_or_default());
                    out.push(format!("Last actions: {}.", join(log[log.len().saturating_sub(5)..].iter().map(line).collect())));
                }
                if st.kept["lockdowns"].as_object().is_some_and(|o| !o.is_empty()) {
                    out.push("Raid guard slow mode is on.".into());
                }
                out.join(" ")
            }
            "allow" | "deny" => {
                let ok = act == "allow";
                let (k, p, f) = self.find(a);
                if k.is_empty() {
                    return "Which one? Put its id in id (action status lists them).".into();
                }
                if let Some(p) = p {
                    let (kind, name) = (str_of(&p["kind"]), str_of(&p["name"]));
                    return match d.order_answer(&k, ok, "you, in chat") {
                        Err(e) if e.starts_with("already") => format!("{k} is {e}. Nothing changed."),
                        Err(e) => format!("Couldn't {kind} {name}: {e}"),
                        Ok(()) if ok => format!("{} {name} from the server.", past(&kind)),
                        Ok(()) => format!("Left {name} alone: no {kind}, and their holding timeout is lifted."),
                    };
                }
                if let Some(f) = f {
                    return match d.order_settle(&k, ok, "you, in chat") {
                        Err(e) => format!("Flag {k} is {e}. Nothing changed."),
                        Ok(()) if ok => format!("Deleted {}'s flagged message and warned them ({} warnings now).", str_of(&f["name"]), d.warnings(&str_of(&f["guildId"]), &str_of(&f["userId"]), false)),
                        Ok(()) => format!("Flag {k} closed as fine. Nothing deleted."),
                    };
                }
                let st = d.order.lock().unwrap();
                let any = !st.list("pending", "waiting").is_empty() || !st.list("flags", "open").is_empty();
                format!("Nothing waits with id {k}. {}", if any { "Use action status to see the ids." } else { "Nothing waits at all." })
            }
            "lockdown" | "unlock" => {
                let (id, name) = match self.server(&str_of(&a["server"])) {
                    Ok(g) => g,
                    Err(e) => return e,
                };
                if act == "unlock" {
                    return if d.unlock(&id, "you, in chat") { format!("Slow mode on {name} is back as it was.") } else { format!("{name} isn't in slow mode. Nothing changed.") };
                }
                if d.order.lock().unwrap().kept["lockdowns"].get(&id).is_some() {
                    return format!("{name} is already in slow mode. Nothing changed.");
                }
                let min = s["raidMinutes"].as_i64().unwrap_or(15);
                if d.lockdown(&id, min, "asked in chat", "you, in chat") {
                    format!("Slow mode {} s on {name}'s channels for {}, then back as it was.", s["raidSlow"], span(min))
                } else {
                    format!("Couldn't start slow mode on {name}. The bot needs the Manage Channels permission.")
                }
            }
            _ => format!("There's no action \"{}\". Use status, allow, deny, lockdown or unlock.", str_of(&a["action"])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Asked, Fake};
    use super::*;

    const TOKEN: &str = "abcdefghijabcdefghijabcd.abcdef.abcdefghijabcdefghijabcdefg";
    const OWNER: &str = "200000000000000001";
    const SAM: &str = "300000000000000001";
    const CH: &str = "100000000000000001";

    fn bot(order: Value) -> (Arc<Discord>, Arc<Fake>) {
        let mut order = order;
        order["enabled"] = json!(true);
        let h = Fake::new(json!({ "discord": { "enabled": true, "ownerId": OWNER, "mod": order } }), &[(super::super::discord::TOKEN_ENV, TOKEN)]);
        let d = Discord::new(h.clone(), None);
        d.sync();
        d.order_guild(&json!({ "id": "1", "name": "Club", "owner_id": "5", "roles": [{ "id": "77", "name": "mods", "permissions": "8192" }, { "id": "400000000000000001", "name": "Gamer", "permissions": "0" }] }));
        h.take_asked();
        (d, h)
    }
    fn msg(who: &str, id: &str, text: &str) -> Value {
        json!({ "id": id, "guild_id": "1", "channel_id": CH, "author": { "id": who, "username": "sam" }, "content": text })
    }
    fn did(a: &[Asked]) -> Vec<String> {
        a.iter().map(|x| format!("{} {}", x.method, x.url.trim_start_matches("https://discord.com/api/v10"))).collect()
    }

    #[test]
    fn words_are_read_through_their_disguises() {
        assert_eq!(normal_word("Sp\u{e4}\u{e4}M3r!"), "spameri");
        assert_eq!(words_of("s p a m is here"), ["spam", "is", "here"]);
        let s = json!({ "words": ["badword"], "slurs": true });
        assert_eq!(word_hit("a B4DW0RD here", &s), gone("blocked word"));
        assert_eq!(word_hit("xxbadwordxx", &s), look("a blocked word inside other letters"));
        assert_eq!(word_hit("have a lovely day everyone, the assassin class is fun", &s), None);
        for l in [slur_hashes::DELETE, slur_hashes::FLAG] {
            assert!(l.windows(2).all(|w| w[0] < w[1]) && l.iter().all(|h| h.len() == 16));
        }
    }

    #[test]
    fn links_that_pretend_are_scams_and_real_ones_are_not() {
        let s = settings(&json!({ "discord": { "mod": { "links": ["https://Bad.example/x"], "invites": true } } }));
        let hit = |t: &str| link_hit(t, &s, false).map(|h| (h.rule, h.delete));
        assert_eq!(hit("see https://discord.com/channels/1"), None);
        assert!(hit("https://dlscord-gift.example/nitro").unwrap().0.starts_with("scam link"));
        assert!(hit("https://steamcornmunity.example").is_some_and(|h| h.1));
        assert_eq!(hit("http://a.bad.example/y"), Some(("blocked link", true)));
        assert_eq!(hit("http://notbad.example/y"), None);
        assert_eq!(hit("http://10.1.2.3:80/x"), Some(("a link to a bare address", false)));
        assert_eq!(hit("discord.gg/abc"), Some(("invite to another server", true)));
        assert_eq!(hit("free nitro https://a.example"), Some(("scam link (free-gift bait)", true)));
        assert!(link_hit("https://a.example", &s, true).is_some_and(|h| !h.delete));
    }

    #[test]
    fn warnings_climb_to_a_kick_that_waits_for_the_owner() {
        let (d, h) = bot(json!({ "words": "badword", "warnTimeout": 1, "kickAt": 2, "banAt": 0 }));
        assert!(d.order_message(&msg(SAM, "900000000000000001", "badword")));
        let a = did(&h.take_asked());
        assert_eq!(a[0], format!("DELETE /channels/{CH}/messages/900000000000000001"));
        assert!(a.contains(&format!("PATCH /guilds/1/members/{SAM}")), "{a:?}");
        h.later(60_000);
        h.take_asked();
        assert!(d.order_message(&msg(SAM, "900000000000000002", "badword")));
        let a = did(&h.take_asked());
        assert!(!a.contains(&format!("DELETE /guilds/1/members/{SAM}")), "no kick before the OK: {a:?}");
        let w = d.order_view()["waiting"].clone();
        assert_eq!((w[0]["kind"].clone(), w[0]["name"].clone()), (json!("kick"), json!("sam")));
        let t = Tool(d.clone());
        let args = json!({ "action": "approve", "id": w[0]["id"] });
        assert!(t.card(&args).unwrap().starts_with("Kick sam from the Discord server"));
        assert!(t.card(&json!({ "action": "deny", "id": w[0]["id"] })).is_none());
        assert_eq!(t.run(&args), "Kicked sam from the server.");
        assert_eq!(did(&h.take_asked())[0], format!("DELETE /guilds/1/members/{SAM}"));
        assert!(t.run(&args).contains("already done"));
        assert!(t.run(&json!({})).starts_with("No kick or ban waits."));
    }

    #[test]
    fn a_flood_goes_and_moderators_are_left_alone() {
        let (d, h) = bot(json!({ "floodCount": 3, "dupeCount": 20 }));
        for i in 1..=2 {
            assert!(!d.order_message(&msg(SAM, &format!("90000000000000000{i}"), &format!("line {i}"))));
        }
        assert!(d.order_message(&msg(SAM, "900000000000000003", "line 3")));
        assert_eq!(did(&h.take_asked()).iter().filter(|x| x.starts_with("DELETE")).count(), 3, "and the ones just before");
        for i in 1..=5 {
            let mut m = msg("300000000000000002", &format!("91000000000000000{i}"), "line");
            m["member"] = json!({ "roles": ["77"] });
            assert!(!d.order_message(&m));
        }
        assert!(h.take_asked().is_empty());
    }

    #[test]
    fn commands_listen_to_moderators_only_and_roles_to_anyone() {
        let (d, h) = bot(json!({ "selfRoles": "400000000000000001" }));
        assert!(!d.order_message(&msg(SAM, "1", "!ban <@300000000000000009> no")), "not a moderator: not heard");
        assert!(h.take_asked().is_empty());
        assert!(d.order_message(&msg(OWNER, "1", "!ban <@300000000000000009> spam bot")));
        assert_eq!(did(&h.take_asked())[0], "PUT /guilds/1/bans/300000000000000009", "the owner's own ban needs no second OK");
        assert!(d.order_message(&msg(SAM, "1", "!role gamer")));
        assert_eq!(did(&h.take_asked())[0], format!("PUT /guilds/1/members/{SAM}/roles/400000000000000001"));
        assert!(d.order_message(&msg(SAM, "1", "!report <@300000000000000009> rude")));
        assert_eq!(d.order_view()["flags"][0]["why"], "report: rude");
    }

    #[test]
    fn a_raid_slows_the_server_and_then_lets_go() {
        let (d, h) = bot(json!({ "raid": true, "raidJoins": 3, "raidMinutes": 1 }));
        assert_eq!(d.order_intents(), MEMBERS_INTENT);
        let join = |n: u8| d.order_joined(&json!({ "guild_id": "1", "user": { "id": format!("30000000000000000{n}") } }));
        join(1);
        join(2);
        h.answer(200, json!([{ "id": "11", "type": 0, "rate_limit_per_user": 5 }, { "id": "12", "type": 2 }]));
        join(3);
        let a = h.take_asked();
        assert_eq!((did(&a)[1].as_str(), a[1].body["rate_limit_per_user"].clone()), ("PATCH /channels/11", json!(30)));
        assert_eq!(a.len(), 2, "voice channels are left alone");
        h.later(62_000);
        assert_eq!(h.take_asked()[0].body["rate_limit_per_user"], 5);
        assert_eq!(d.order_view()["lockdowns"], 0);
    }

    #[test]
    fn a_models_look_at_a_flag_can_only_delete_and_warn() {
        let (d, h) = bot(json!({ "askBrain": true }));
        let mut m = msg(SAM, "900000000000000001", "look https://a.example");
        m["member"] = json!({ "joined_at": js::iso_time((h.now_ms() - 1000) as f64) });
        assert!(!d.order_message(&m), "flagged, not removed");
        assert_eq!((h.guests()[0].0.as_str(), h.guests()[0].2["tools"].clone()), (REVIEW_SESSION, json!([])));
        let ev = |v: Value| d.watch(&v);
        ev(json!({ "type": "token", "sessionId": REVIEW_SESSION, "turnId": "job1", "text": "<think>hm</think>REMOVE, spam" }));
        h.take_asked();
        ev(json!({ "type": "done", "sessionId": REVIEW_SESSION, "turnId": "job1" }));
        assert_eq!(did(&h.take_asked())[0], format!("DELETE /channels/{CH}/messages/900000000000000001"));
        assert_eq!(d.order_view()["flags"], json!([]));
    }

    #[test]
    fn settings_keep_their_types_and_ranges() {
        let p = clean_patch(&json!({ "enabled": "yes", "kickAt": 999, "prefix": "abc", "logChannel": "x", "words": "One, two\none", "other": 1 }));
        assert_eq!(p, json!({ "enabled": false, "kickAt": 50, "logChannel": "", "words": ["one", "two"] }));
        assert_eq!((minutes_of("2h"), minutes_of("30"), minutes_of("x"), minutes_of("99999w")), (120, 30, 0, MAX_TIMEOUT_MIN));
        let s = settings(&json!({}));
        assert_eq!([1, 2, 3, 4, 5].map(|n| ladder(n, &s)), [Step::Warn, Step::Timeout(10), Step::Timeout(20), Step::Kick, Step::Ban]);
    }
}
