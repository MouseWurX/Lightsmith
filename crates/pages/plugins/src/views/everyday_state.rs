//! The Everyday page's state, kept apart from drawing so it is tested without a window: what the page asked the
//! brain, what came back, and the words each card shows. Every call is a `Req`; the view runs it.
//!
//! The brain answers (Bob's everyday helpers, crates/brain/src/everyday.rs and Bob's src/everyday-routes.js):
//!   GET  /api/settings                    the four switches (todayCard, focusTimer, receipts, weeklyDigest), todayPlace
//!   POST /api/settings {key: value}       one switch, or the weather location
//!   GET  /api/everyday/today              the today card ({off: true} while its switch is off)
//!   GET  /api/everyday/focus              the focus timer ({on, minutes, until, leftSeconds, held})
//!   POST /api/everyday/focus {minutes}|{stop: true}
//!   GET  /api/everyday/spending           the spending sheet's newest 500 lines and its totals
//!   POST /api/everyday/spending {remove}  one line off
//!   GET  /api/everyday/spending.csv       the whole sheet as a spreadsheet file (saved where you pick)
//!   POST /api/digest/now                  this week's digest, written now and shown in Chat
//! and the "focus-done" event when a focus run ends.
use super::kit::{count, list, n, plain, s};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Focus lengths offered when the page file names none (Bob's choices).
pub const FOCUS_DEFAULT: &[i64] = &[15, 25, 45, 60];
/// The longest focus run the brain takes.
pub const FOCUS_MAX: i64 = 240;

/// The four switches this page shows, in the order of its cards: (settings key, everyday name, one sentence).
pub const SWITCHES: &[(&str, &str, &str)] = &[
    ("todayCard", "Today card", "Weather, reminders, scheduled tasks and the last check-in, for today."),
    ("focusTimer", "Focus timer", "Notifications wait until the timer ends; you get a summary instead."),
    ("receipts", "Receipt tracker", "The assistant adds receipts you attach in Chat to a spending sheet."),
    ("weeklyDigest", "Sunday digest", "Every Sunday from 9 AM, a short summary of the week's chats and reminders."),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    Get { tag: String, path: String },
    Post { tag: String, path: String, body: Value },
    /// Saves the spending sheet as a CSV file at this path.
    SaveCsv { path: PathBuf },
}

fn get(tag: &str, path: &str) -> Req { Req::Get { tag: tag.into(), path: path.into() } }
fn post(tag: &str, path: &str, body: Value) -> Req { Req::Post { tag: tag.into(), path: path.into(), body } }

/// What a note under the page title says, and whether it is good news.
#[derive(Debug, Clone, PartialEq)]
pub enum Note { Ok(String), Bad(String) }

#[derive(Default)]
pub struct State {
    /// The answer to GET /api/settings, or None before it came.
    pub settings: Option<Value>,
    pub today: Option<Value>,
    pub focus: Value,
    /// Seconds left on the focus timer when its answer came, and the seconds since then (the view adds them up).
    pub focus_left: i64,
    pub spending: Option<Value>,
    /// The weather location as typed, and whether it was filled from the settings yet.
    pub place: String,
    place_loaded: bool,
    /// Calls on their way, by tag.
    pub pending: BTreeSet<String>,
    /// Errors per card ("today", "focus", "spending", "settings").
    pub errors: Vec<(String, String)>,
    /// The spending line waiting for a second press of Delete.
    pub confirm_remove: Option<String>,
    pub note: Option<Note>,
    loaded: bool,
}

impl State {
    pub fn new() -> Self { State { focus: json!({ "on": false }), ..Default::default() } }

    fn ask(&mut self, r: Req, out: &mut Vec<Req>) {
        let tag = match &r { Req::Get { tag, .. } | Req::Post { tag, .. } => tag.clone(), Req::SaveCsv { .. } => "csv".into() };
        if self.pending.insert(tag) {
            out.push(r);
        }
    }

    pub fn busy(&self, tag: &str) -> bool { self.pending.contains(tag) }
    pub fn error(&self, card: &str) -> Option<&str> { self.errors.iter().find(|(c, _)| c == card).map(|(_, e)| e.as_str()) }
    fn set_error(&mut self, card: &str, e: Option<String>) {
        self.errors.retain(|(c, _)| c != card);
        if let Some(e) = e { self.errors.push((card.into(), e)); }
    }

    /// Whether a switch is on, as the brain last said.
    pub fn on(&self, key: &str) -> bool { self.settings.as_ref().and_then(|s| s.get(key)).and_then(Value::as_bool).unwrap_or(false) }

    /// The first time the page is drawn: read everything once. Nothing is read when the window opens.
    pub fn first_show(&mut self) -> Vec<Req> {
        if self.loaded { return Vec::new(); }
        self.loaded = true;
        self.refresh()
    }

    /// Reads every card again.
    pub fn refresh(&mut self) -> Vec<Req> {
        let mut out = Vec::new();
        for r in [get("settings", "/api/settings"), get("today", "/api/everyday/today"), get("focus", "/api/everyday/focus"), get("spending", "/api/everyday/spending")] {
            self.ask(r, &mut out);
        }
        out
    }

    /// Turns one of the four switches on or off.
    pub fn set_switch(&mut self, key: &str, on: bool) -> Vec<Req> {
        let mut out = Vec::new();
        if SWITCHES.iter().any(|(k, _, _)| *k == key) {
            self.note = None;
            self.ask(post(&format!("set:{key}"), "/api/settings", json!({ key: on })), &mut out);
        }
        out
    }

    /// Saves the weather location as typed (empty takes the weather off the card).
    pub fn save_place(&mut self) -> Vec<Req> {
        let mut out = Vec::new();
        self.ask(post("set:todayPlace", "/api/settings", json!({ "todayPlace": self.place.trim() })), &mut out);
        out
    }

    pub fn place_changed(&self) -> bool {
        let saved = self.settings.as_ref().map(|s| s_or(s, "todayPlace")).unwrap_or_default();
        self.place.trim() != saved.trim()
    }

    /// Reads the focus timer again.
    pub fn reload_focus(&mut self) -> Vec<Req> {
        let mut out = Vec::new();
        self.ask(get("focus", "/api/everyday/focus"), &mut out);
        out
    }

    pub fn focus_start(&mut self, minutes: i64) -> Vec<Req> {
        let mut out = Vec::new();
        self.note = None;
        self.ask(post("focus-start", "/api/everyday/focus", json!({ "minutes": minutes })), &mut out);
        out
    }

    pub fn focus_stop(&mut self) -> Vec<Req> {
        let mut out = Vec::new();
        self.ask(post("focus-stop", "/api/everyday/focus", json!({ "stop": true })), &mut out);
        out
    }

    /// Delete on a spending line: the first press asks, the second takes it off.
    pub fn remove_line(&mut self, id: &str) -> Vec<Req> {
        let mut out = Vec::new();
        if self.confirm_remove.as_deref() != Some(id) {
            self.confirm_remove = Some(id.to_string());
            return out;
        }
        self.confirm_remove = None;
        self.ask(post("spend-remove", "/api/everyday/spending", json!({ "remove": id })), &mut out);
        out
    }

    pub fn save_csv(&mut self, path: PathBuf) -> Vec<Req> {
        let mut out = Vec::new();
        self.ask(Req::SaveCsv { path }, &mut out);
        out
    }

    pub fn digest_now(&mut self) -> Vec<Req> {
        let mut out = Vec::new();
        self.note = None;
        self.ask(post("digest", "/api/digest/now", json!({})), &mut out);
        out
    }

    /// The seconds left on a running focus timer, `elapsed` seconds after its answer came.
    pub fn focus_left_after(&self, elapsed: i64) -> Option<i64> {
        self.focus.get("on").and_then(Value::as_bool).filter(|on| *on).map(|_| (self.focus_left - elapsed).max(0))
    }

    /// A brain event. Returns calls to make (the focus timer ended: read it again).
    pub fn on_event(&mut self, ev: &Value) -> Vec<Req> {
        if s(ev, "type") != "focus-done" { return Vec::new(); }
        self.focus = json!({ "on": false });
        self.focus_left = 0;
        let text = plain(s(ev, "text"));
        self.note = Some(Note::Ok(if text.is_empty() { "The focus timer ended.".into() } else { text }));
        let mut out = Vec::new();
        self.ask(get("focus", "/api/everyday/focus"), &mut out);
        out
    }

    /// The answer to a call. Returns calls that follow from it.
    pub fn on_reply(&mut self, tag: &str, result: Result<Value, String>) -> Vec<Req> {
        self.pending.remove(tag);
        let mut out = Vec::new();
        match (tag, result) {
            ("settings", Ok(v)) => {
                if !self.place_loaded {
                    self.place = s_or(&v, "todayPlace");
                    self.place_loaded = true;
                }
                self.settings = Some(v);
                self.set_error("settings", None);
            }
            ("settings", Err(e)) => self.set_error("settings", Some(e)),
            ("today", Ok(v)) => { self.today = Some(v); self.set_error("today", None); }
            ("today", Err(e)) => self.set_error("today", Some(e)),
            ("focus" | "focus-start" | "focus-stop", Ok(v)) => {
                self.focus_left = n(&v, "leftSeconds", 0);
                if tag == "focus-start" && v.get("on").and_then(Value::as_bool) == Some(true) {
                    let m = n(&v, "minutes", 0);
                    self.note = Some(Note::Ok(format!("Focus timer on for {}. Notifications wait until it ends.", count(m, "minute", "minutes"))));
                }
                self.focus = v;
                self.set_error("focus", None);
            }
            ("focus" | "focus-start" | "focus-stop", Err(e)) => self.set_error("focus", Some(e)),
            ("spending", Ok(v)) => { self.spending = Some(v); self.set_error("spending", None); }
            ("spending", Err(e)) => self.set_error("spending", Some(e)),
            ("spend-remove", Ok(_)) => {
                self.note = Some(Note::Ok("Line deleted from the spending sheet.".into()));
                self.ask(get("spending", "/api/everyday/spending"), &mut out);
            }
            ("spend-remove", Err(e)) => self.note = Some(Note::Bad(format!("The line wasn't deleted: {e}"))),
            ("csv", Ok(v)) => self.note = Some(Note::Ok(format!("Spending sheet saved as {}.", s(&v, "name")))),
            ("csv", Err(e)) => self.note = Some(Note::Bad(format!("The spending sheet wasn't saved: {e}"))),
            ("digest", Ok(v)) => self.note = Some(Note::Ok(digest_words(&v))),
            ("digest", Err(e)) => self.note = Some(Note::Bad(format!("The digest wasn't written: {e}"))),
            (t, r) if t.starts_with("set:") => {
                let key = &t[4..];
                match r {
                    Ok(_) => {
                        if key == "todayPlace" { self.place_loaded = false; }
                        self.ask(get("settings", "/api/settings"), &mut out);
                        // The card the switch belongs to shows what it now holds.
                        match key {
                            "todayCard" | "todayPlace" => self.ask(get("today", "/api/everyday/today"), &mut out),
                            "focusTimer" => self.ask(get("focus", "/api/everyday/focus"), &mut out),
                            "receipts" => self.ask(get("spending", "/api/everyday/spending"), &mut out),
                            _ => {}
                        }
                    }
                    Err(e) => {
                        let name = SWITCHES.iter().find(|(k, _, _)| *k == key).map(|(_, n, _)| *n).unwrap_or("Weather location");
                        self.note = Some(Note::Bad(format!("{name} wasn't changed: {e}")));
                    }
                }
            }
            _ => {}
        }
        out
    }
}

fn s_or(v: &Value, key: &str) -> String { s(v, key).to_string() }

/// "Week of 2026-11-30 to 2026-12-06: 4 chats, 1 reminder, nothing noticed. It's in Chat."
pub fn digest_words(v: &Value) -> String {
    let c = v.get("counts").cloned().unwrap_or(Value::Null);
    let noticed = n(&c, "noticed", 0);
    let title = s(v, "title");
    let what = format!("{}, {}, {}", count(n(&c, "chats", 0), "chat", "chats"), count(n(&c, "reminders", 0), "reminder", "reminders"),
        if noticed == 0 { "nothing noticed".to_string() } else { count(noticed, "thing noticed", "things noticed") });
    format!("{}: {what}. The digest is in Chat.", if title.is_empty() { "This week's digest" } else { title })
}

/// Local time of an ISO moment ("2026-12-06T16:30:00.000Z") as "4:30 PM", given minutes ahead of UTC at that
/// moment. "" for text that isn't a moment.
pub fn clock(iso: &str, offset_min: impl Fn(i64) -> i64) -> String {
    let Some(ms) = iso_ms(iso) else { return String::new() };
    let local = ms.div_euclid(60_000) + offset_min(ms);
    let (h, m) = (local.div_euclid(60).rem_euclid(24), local.rem_euclid(60));
    let (h12, half) = match h { 0 => (12, "AM"), 1..=11 => (h, "AM"), 12 => (12, "PM"), _ => (h - 12, "PM") };
    format!("{h12}:{m:02} {half}")
}

/// Milliseconds since 1970 of "YYYY-MM-DDTHH:MM[:SS[.fff]]Z" (the brain's toISOString), or None.
pub fn iso_ms(iso: &str) -> Option<i64> {
    let b = iso.as_bytes();
    if b.len() < 17 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || !iso.ends_with('Z') { return None; }
    let num = |a: usize, z: usize| iso.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?);
    let sec = if b.len() >= 19 && b[16] == b':' { num(17, 19)? } else { 0 };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 { return None; }
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000)
}

/// "Saturday, December 6" for an ISO moment, in local time.
pub fn day_words(iso: &str, offset_min: impl Fn(i64) -> i64) -> String {
    let Some(ms) = iso_ms(iso) else { return String::new() };
    let days = (ms + offset_min(ms) * 60_000).div_euclid(86_400_000);
    // civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    const DAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    format!("{}, {} {d}", DAYS[days.rem_euclid(7) as usize], MONTHS[(m - 1) as usize])
}

/// The weather line of the today card, or "" with no place set.
pub fn weather_words(w: &Value) -> String {
    if !w.is_object() { return String::new(); }
    let place = plain(s(w, "place"));
    if !s(w, "error").is_empty() { return format!("{place}: {}", plain(s(w, "error"))); }
    let unit = { let u = s(w, "unit"); if u.is_empty() { "\u{b0}C" } else { u } };
    let num = |k: &str| w.get(k).and_then(Value::as_f64).map(|f| format!("{}", f.round() as i64));
    let mut parts = vec![{ let sky = plain(s(w, "sky")); if sky.is_empty() { "weather".to_string() } else { super::kit::cap(&sky) } }];
    if let Some(h) = num("high") { parts.push(format!("high {h}{unit}")); }
    if let Some(l) = num("low") { parts.push(format!("low {l}{unit}")); }
    if let Some(r) = num("rain") { parts.push(format!("{r}% chance of rain")); }
    format!("{place}: {}", parts.join(", "))
}

/// The today card's lines: (time or "", words). Weather first, then reminders and scheduled tasks in time order,
/// then the last check-in.
pub fn today_lines(c: &Value, offset_min: impl Fn(i64) -> i64 + Copy) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let w = weather_words(c.get("weather").unwrap_or(&Value::Null));
    if !w.is_empty() { out.push((String::new(), w)); }
    let mut timed: Vec<(i64, String, String)> = Vec::new();
    for r in list(c, "reminders") {
        let at = s(r, "at");
        timed.push((iso_ms(at).unwrap_or(0), clock(at, offset_min), format!("Reminder: {}", plain(s(r, "text")))));
    }
    for e in list(c, "schedules") {
        let at = s(e, "at");
        timed.push((iso_ms(at).unwrap_or(0), clock(at, offset_min), format!("Scheduled task: {}", plain(s(e, "name")))));
    }
    timed.sort_by_key(|t| t.0);
    out.extend(timed.into_iter().map(|(_, t, w)| (t, w)));
    if let Some(ck) = c.get("checkin").filter(|v| v.is_object()) {
        let found: Vec<String> = list(ck, "found").iter().filter_map(Value::as_str).map(plain).filter(|f| !f.is_empty()).collect();
        let words = if found.is_empty() { "Last check-in: nothing needs you.".to_string() } else { format!("Last check-in found: {}", found.join("; ")) };
        out.push((clock(s(ck, "at"), offset_min), words));
    }
    out
}

/// "December 2026" for "2026-12"; anything else as it is.
pub fn month_words(ym: &str) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    match ym.split_once('-').and_then(|(y, m)| Some((y, m.parse::<usize>().ok().filter(|m| (1..=12).contains(m))?))) {
        Some((y, m)) if y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()) => format!("{} {y}", MONTHS[m - 1]),
        _ => plain(ym),
    }
}

/// "12:05" or "1:02:05" for seconds left.
pub fn left_words(secs: i64) -> String {
    let secs = secs.max(0);
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// The focus lengths from the page file's data ("focusMinutes": [..]), else Bob's.
pub fn focus_choices(data: &Value) -> Vec<i64> {
    let picked: Vec<i64> = list(data, "focusMinutes").iter().filter_map(Value::as_i64).filter(|m| (1..=FOCUS_MAX).contains(m)).take(6).collect();
    if picked.is_empty() { FOCUS_DEFAULT.to_vec() } else { picked }
}

/// A sum of money with two places ("12.5" -> "12.50").
pub fn money(v: &Value) -> String {
    match v {
        Value::Number(x) => format!("{:.2}", x.as_f64().unwrap_or(0.0)),
        Value::String(t) => t.parse::<f64>().map(|f| format!("{f:.2}")).unwrap_or_else(|_| plain(t)),
        _ => String::new(),
    }
}

/// Totals in a map of "key currency" -> sum, as ("key", "12.50 CAD"), in the map's order.
pub fn totals(m: Option<&Value>) -> Vec<(String, String)> {
    let Some(o) = m.and_then(Value::as_object) else { return Vec::new() };
    o.iter().map(|(k, v)| {
        let (name, cur) = k.rsplit_once(' ').unwrap_or((k.as_str(), ""));
        (plain(name), format!("{} {cur}", money(v)).trim().to_string())
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MDT: fn(i64) -> i64 = |_| -7 * 60;

    #[test]
    fn nothing_is_read_until_the_page_is_shown_and_then_only_once() {
        let mut st = State::new();
        let first = st.first_show();
        let paths: Vec<String> = first.iter().map(|r| match r { Req::Get { path, .. } => path.clone(), _ => String::new() }).collect();
        assert_eq!(paths, ["/api/settings", "/api/everyday/today", "/api/everyday/focus", "/api/everyday/spending"]);
        assert!(st.first_show().is_empty());
        assert!(st.refresh().is_empty(), "calls already on their way aren't sent twice");
        st.on_reply("today", Ok(json!({ "off": true })));
        assert_eq!(st.refresh().len(), 1);
    }

    #[test]
    fn a_switch_is_saved_then_its_card_is_read_again() {
        let mut st = State::new();
        let r = st.set_switch("todayCard", true);
        assert_eq!(r, vec![Req::Post { tag: "set:todayCard".into(), path: "/api/settings".into(), body: json!({ "todayCard": true }) }]);
        assert!(st.set_switch("lock", true).is_empty(), "only the page's own switches");
        let next = st.on_reply("set:todayCard", Ok(json!({ "todayCard": true })));
        assert_eq!(next.len(), 2);
        assert!(matches!(&next[1], Req::Get { path, .. } if path == "/api/everyday/today"));
        st.set_switch("receipts", true);
        st.on_reply("set:receipts", Err("The brain said no.".into()));
        assert_eq!(st.note, Some(Note::Bad("Receipt tracker wasn't changed: The brain said no.".into())));
    }

    #[test]
    fn the_place_comes_from_settings_once_and_is_saved_trimmed() {
        let mut st = State::new();
        st.on_reply("settings", Ok(json!({ "todayPlace": "Edmonton", "todayCard": true })));
        assert!(st.on("todayCard") && !st.on("receipts"));
        assert_eq!(st.place, "Edmonton");
        st.place = "Calgary ".into();
        st.on_reply("settings", Ok(json!({ "todayPlace": "Edmonton" })));
        assert_eq!(st.place, "Calgary ", "typing isn't overwritten by a later read");
        assert!(st.place_changed());
        assert_eq!(st.save_place(), vec![Req::Post { tag: "set:todayPlace".into(), path: "/api/settings".into(), body: json!({ "todayPlace": "Calgary" }) }]);
        st.on_reply("set:todayPlace", Ok(json!({})));
        st.on_reply("settings", Ok(json!({ "todayPlace": "Calgary" })));
        assert_eq!(st.place, "Calgary");
        assert!(!st.place_changed());
    }

    #[test]
    fn the_focus_timer_counts_down_and_ends_on_the_event() {
        let mut st = State::new();
        assert_eq!(st.focus_left_after(0), None);
        st.focus_start(25);
        st.on_reply("focus-start", Ok(json!({ "on": true, "minutes": 25, "leftSeconds": 1500 })));
        assert_eq!(st.note, Some(Note::Ok("Focus timer on for 25 minutes. Notifications wait until it ends.".into())));
        assert_eq!(st.focus_left_after(65), Some(1435));
        assert_eq!(left_words(1435), "23:55");
        assert_eq!(st.focus_left_after(5000), Some(0));
        let r = st.on_event(&json!({ "type": "focus-done", "text": "\u{23F1} 25 minutes of focus. 2 replies came in." }));
        assert_eq!(r.len(), 1);
        assert_eq!(st.focus_left_after(0), None);
        assert_eq!(st.note, Some(Note::Ok("25 minutes of focus. 2 replies came in.".into())));
        assert!(st.on_event(&json!({ "type": "token" })).is_empty());
        st.on_reply("focus-stop", Err("Can't reach the brain.".into()));
        assert_eq!(st.error("focus"), Some("Can't reach the brain."));
    }

    #[test]
    fn deleting_a_line_takes_two_presses_and_reads_the_sheet_again() {
        let mut st = State::new();
        assert!(st.remove_line("r1").is_empty());
        assert_eq!(st.confirm_remove.as_deref(), Some("r1"));
        assert!(st.remove_line("r2").is_empty(), "another line asks again");
        let r = st.remove_line("r2");
        assert_eq!(r, vec![Req::Post { tag: "spend-remove".into(), path: "/api/everyday/spending".into(), body: json!({ "remove": "r2" }) }]);
        let next = st.on_reply("spend-remove", Ok(json!({ "ok": true })));
        assert!(matches!(&next[0], Req::Get { path, .. } if path == "/api/everyday/spending"));
    }

    #[test]
    fn the_today_card_reads_in_local_time_without_emoji() {
        let c = json!({
            "date": "2026-12-06T19:00:00.000Z",
            "weather": { "place": "Edmonton", "sky": "light snow", "high": -4.6, "low": -12.2, "rain": 20, "unit": "\u{b0}C" },
            "reminders": [{ "text": "Call the garage \u{1F527}", "at": "2026-12-06T22:30:00.000Z" }],
            "schedules": [{ "name": "Back up notes", "at": "2026-12-06T16:00:00.000Z" }],
            "checkin": { "at": "2026-12-06T15:05:00.000Z", "found": [] }
        });
        assert_eq!(day_words(s(&c, "date"), MDT), "Sunday, December 6");
        assert_eq!(today_lines(&c, MDT), vec![
            (String::new(), "Edmonton: Light snow, high -5\u{b0}C, low -12\u{b0}C, 20% chance of rain".to_string()),
            ("9:00 AM".to_string(), "Scheduled task: Back up notes".to_string()),
            ("3:30 PM".to_string(), "Reminder: Call the garage".to_string()),
            ("8:05 AM".to_string(), "Last check-in: nothing needs you.".to_string()),
        ]);
        assert_eq!(weather_words(&json!({ "place": "Nowhere", "error": "The weather service didn't answer (timeout)." })), "Nowhere: The weather service didn't answer (timeout).");
        assert!(today_lines(&json!({ "weather": null, "reminders": [], "schedules": [], "checkin": null }), MDT).is_empty());
    }

    #[test]
    fn times_and_dates_are_worked_out_exactly() {
        assert_eq!(iso_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(iso_ms("2026-12-06T19:49:21Z"), Some(1_796_586_561_000));
        assert_eq!(iso_ms("2026-12-06 19:49"), None);
        assert_eq!(clock("2026-12-07T05:15:00.000Z", MDT), "10:15 PM");
        assert_eq!(clock("2026-12-07T00:00:00.000Z", |_| 0), "12:00 AM");
        assert_eq!(clock("2026-12-07T12:01:00.000Z", |_| 0), "12:01 PM");
        assert_eq!(day_words("2026-12-07T05:15:00.000Z", MDT), "Sunday, December 6");
        assert_eq!(day_words("2024-02-29T12:00:00Z", |_| 0), "Thursday, February 29");
        assert_eq!(left_words(3725), "1:02:05");
    }

    #[test]
    fn money_totals_and_focus_choices() {
        assert_eq!(month_words("2026-12"), "December 2026");
        assert_eq!(month_words("2026-13"), "2026-13");
        assert_eq!(money(&json!(12.5)), "12.50");
        assert_eq!(money(&json!("7")), "7.00");
        let t = totals(Some(&json!({ "groceries CAD": 54.2, "fuel CAD": 60 })));
        assert!(t.contains(&("groceries".to_string(), "54.20 CAD".to_string())));
        assert!(totals(None).is_empty());
        assert_eq!(focus_choices(&Value::Null), FOCUS_DEFAULT);
        assert_eq!(focus_choices(&json!({ "focusMinutes": [10, 0, 50, 999] })), [10, 50]);
        assert_eq!(digest_words(&json!({ "title": "Week of 2026-11-30 to 2026-12-06", "counts": { "chats": 4, "reminders": 1, "noticed": 0 } })),
            "Week of 2026-11-30 to 2026-12-06: 4 chats, 1 reminder, nothing noticed. The digest is in Chat.");
    }
}
