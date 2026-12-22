// The everyday reads: GET /api/everyday/today (everyday.js todayCard), /api/everyday/focus (Focus.view),
// /api/everyday/profiles (Profiles.view), /api/everyday/spending (receipts.js), GET /api/checkins (CheckIns.view) and
// GET /api/weekly (Weekly.view), with the schedule clock they share (schedules.js cleanWhen, nextAfter, describe and
// Schedules.list). Dates and times are on the computer's own clock (`Machine::local_offset`), as Node's Date reads
// them; the weekly page's days are in the "timeZone" setting.
//
// The weather is the only thing here that leaves the computer: it asks open-meteo.com through `Outside`, so tests pass a
// fake and parity homes never name a place.

use crate::days::{self, tables};
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

fn t(k: &str) -> &'static Value {
    &tables()["everyday"][k]
}

fn data(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "dataDir")))
}

/// `a || b`.
fn or(v: Option<&Value>, b: Value) -> Value {
    match v {
        Some(x) if truthy(Some(x)) => x.clone(),
        _ => b,
    }
}

/// Node's answer for a request from another computer: everyday helpers open only on this one.
fn not_here() -> Reply {
    Reply::err(403, "Everyday helpers only open on this replicant matrix itself.")
}

// ---------------------------------------------------------------- the schedule clock (schedules.js)

/// parseAt: "HH:MM", 24-hour.
fn parse_at(at: Option<&Value>) -> Option<(i64, i64)> {
    let s = if truthy(at) { js::string(at) } else { String::new() };
    let s = js::trim(&s);
    let (h, m) = s.split_once(':')?;
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    if !digits(h) || h.len() > 2 || !digits(m) || m.len() != 2 {
        return None;
    }
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    (h <= 23 && m <= 59).then_some((h, m))
}

/// parseDate: "YYYY-MM-DD" that is a real day (new Date(y, m - 1, d) gives the same month and day back).
fn parse_date(d: Option<&Value>) -> Option<(i64, i64, i64)> {
    let s = if truthy(d) { js::string(d) } else { String::new() };
    let s = js::trim(&s);
    let p: Vec<&str> = s.split('-').collect();
    if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 || !p.iter().all(|x| x.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let (y, mo, dd): (i64, i64, i64) = (p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?);
    // A real day: the day count of the 1st of the next month says how long this one is.
    let len = if (1..=12).contains(&mo) { days::days_from_civil(y + mo / 12, mo % 12 + 1, 1) - days::days_from_civil(y, mo, 1) } else { 0 };
    ((1..=len).contains(&dd)).then_some((y, mo - 1, dd))
}

/// cleanWhen: a schedule's "when", checked. Err carries Node's words.
pub fn clean_when(w: &Value) -> Result<Value, String> {
    if !w.is_object() {
        return Err("Say when it should run.".into());
    }
    let ty = if truthy(w.get("type")) { js::string(w.get("type")) } else { String::new() }.to_lowercase();
    if !["once", "daily", "weekly", "interval"].contains(&ty.as_str()) {
        return Err("When should be once, daily, weekly or every so many minutes.".into());
    }
    if ty == "interval" {
        let every = js::round(js::number(w.get("everyMinutes")));
        if !every.is_finite() || every < 5.0 {
            return Err("Every so many minutes needs at least 5 minutes.".into());
        }
        if every > 60.0 * 24.0 * 31.0 {
            return Err("Every so many minutes can be at most 31 days.".into());
        }
        return Ok(json!({ "type": ty, "everyMinutes": js::num(every) }));
    }
    let (h, m) = parse_at(w.get("at")).ok_or("The time should look like 09:00 (24-hour).")?;
    let mut out = json!({ "type": ty, "at": format!("{h:02}:{m:02}") });
    if ty == "once" {
        parse_date(w.get("date")).ok_or("The date should look like 2026-11-09.")?;
        out["date"] = json!(js::trim(&js::string(w.get("date"))));
    }
    if ty == "weekly" {
        let list: Vec<Value> = match w.get("days") {
            Some(Value::Array(a)) => a.clone(),
            x => vec![x.cloned().unwrap_or(Value::Null)],
        };
        let mut days: Vec<i64> = vec![];
        for d in list {
            let n = js::number(Some(&d));
            if n.fract() == 0.0 && (0.0..=6.0).contains(&n) && !days.contains(&(n as i64)) {
                days.push(n as i64);
            }
        }
        // .sort() with no comparator sorts as text; for 0 to 6 that is the numbers' order.
        days.sort();
        if days.is_empty() {
            return Err("Pick at least one day of the week.".into());
        }
        out["days"] = json!(days);
    }
    Ok(out)
}

/// nextAfter: the first time a "when" falls due after `after` (milliseconds), on the computer's own clock, or None.
/// Err is the TypeError Node throws for a "when" that was never cleaned (no time to read).
pub fn next_after(m: &Machine, when: &Value, after: f64, anchor: f64) -> Result<Option<f64>, String> {
    let ty = when.get("type").and_then(Value::as_str).unwrap_or("");
    if ty == "interval" {
        return Ok(Some(anchor + js::number(when.get("everyMinutes")) * 60_000.0));
    }
    let (h, mi) = parse_at(when.get("at")).ok_or("Cannot destructure property 'h' of 'parseAt(...)' as it is null.")?;
    if ty == "once" {
        let (y, mo, d) = parse_date(when.get("date")).ok_or("Cannot read properties of null (reading 'y')")?;
        let t = days::from_local(m, y, mo, d, h, mi) as f64;
        return Ok((t > after).then_some(t));
    }
    if after.is_nan() {
        return Ok(None);
    }
    let start = days::local(m, after as i64);
    let wanted: Vec<i64> = when.get("days").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).map(|f| f as i64).collect()).unwrap_or_default();
    if ty == "weekly" && when.get("days").is_none_or(|d| !d.is_array() && !d.is_string()) {
        return Err("Cannot read properties of undefined (reading 'includes')".into());
    }
    for i in 0..=8 {
        let t = days::from_local(m, start.y, start.mo, start.d + i, h, mi);
        if t as f64 <= after {
            continue;
        }
        if ty == "weekly" && !wanted.contains(&days::local(m, t).wday) {
            continue;
        }
        return Ok(Some(t as f64));
    }
    Ok(None)
}

/// describe: a "when" in words.
pub fn describe(when: &Value) -> String {
    let ty = when.get("type").and_then(Value::as_str).unwrap_or("");
    let at = js::string(when.get("at"));
    match ty {
        "interval" => {
            let e = js::number(when.get("everyMinutes"));
            if e % 1440.0 == 0.0 {
                let n = e / 1440.0;
                format!("every {}", if n == 1.0 { "day".into() } else { format!("{} days", js::num_text(n)) })
            } else if e % 60.0 == 0.0 {
                let n = e / 60.0;
                format!("every {}", if n == 1.0 { "hour".into() } else { format!("{} hours", js::num_text(n)) })
            } else {
                format!("every {} minutes", js::num_text(e))
            }
        }
        "once" => format!("once, on {} at {at}", js::string(when.get("date"))),
        "daily" => format!("every day at {at}"),
        _ => {
            let names = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
            let d: Vec<Value> = when.get("days").and_then(Value::as_array).cloned().unwrap_or_default();
            let joined = d.iter().map(|x| js::string(Some(x))).collect::<Vec<_>>().join(",");
            let ds = if d.len() == 7 {
                "every day".to_string()
            } else if joined == "1,2,3,4,5" {
                "every weekday".to_string()
            } else {
                let words: Vec<String> = d.iter().map(|x| x.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0).and_then(|f| names.get(f as usize)).map(|s| s.to_string()).unwrap_or_else(|| "undefined".into())).collect();
                let mut s = words.join(", ");
                if let Some(i) = s.rfind(", ") {
                    s = format!("{} and {}", &s[..i], &s[i + 2..]);
                }
                format!("every {s}")
            };
            format!("{ds} at {at}")
        }
    }
}

/// Date.parse for the times Bob writes: ISO dates and times, with Z, an offset, or none (a date alone is UTC, a date
/// with a time and no zone is local). Anything else is NaN; other forms Date.parse takes are not ported.
pub fn date_parse(m: &Machine, s: &str) -> f64 {
    let b = s.as_bytes();
    let num = |a: usize, n: usize| -> Option<i64> { s.get(a..a + n).filter(|x| x.bytes().all(|c| c.is_ascii_digit())).and_then(|x| x.parse().ok()) };
    let (Some(y), Some(mo), Some(d)) = (num(0, 4), num(5, 2), num(8, 2)) else { return f64::NAN };
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return f64::NAN;
    }
    if b.len() == 10 {
        return days::wall_ms(y, mo - 1, d, 0, 0) as f64;
    }
    if b.get(10) != Some(&b'T') || b.get(13) != Some(&b':') {
        return f64::NAN;
    }
    let (Some(h), Some(mi)) = (num(11, 2), num(14, 2)) else { return f64::NAN };
    let mut i = 16;
    let (mut sec, mut ms) = (0, 0);
    if b.get(i) == Some(&b':') {
        let Some(x) = num(i + 1, 2) else { return f64::NAN };
        sec = x;
        i += 3;
        if b.get(i) == Some(&b'.') {
            let start = i + 1;
            let mut j = start;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j == start {
                return f64::NAN;
            }
            let frac = &s[start..j.min(start + 3)];
            ms = format!("{frac:0<3}").parse().unwrap_or(0);
            i = j;
        }
    }
    if h > 24 || mi > 59 || sec > 59 || (h == 24 && (mi > 0 || sec > 0 || ms > 0)) {
        return f64::NAN;
    }
    let wall = days::wall_ms(y, mo - 1, d, h, mi) + sec * 1000 + ms;
    match &s[i..] {
        "" => (days::from_local(m, y, mo - 1, d, h, mi) + sec * 1000 + ms) as f64,
        "Z" => wall as f64,
        z if (z.starts_with('+') || z.starts_with('-')) && z.len() == 6 && z.as_bytes()[3] == b':' => {
            let (Some(oh), Some(om)) = (num(i + 1, 2), num(i + 4, 2)) else { return f64::NAN };
            let off = (oh * 60 + om) * if z.starts_with('-') { -1 } else { 1 };
            (wall - off * 60_000) as f64
        }
        _ => f64::NAN,
    }
}

/// `Date.parse(x) || ...` style: a time Bob wrote, NaN for anything that isn't one. A number stays a number (toMs).
fn to_ms(m: &Machine, v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) if !s.is_empty() => date_parse(m, s),
        Some(x) if truthy(Some(x)) => date_parse(m, &js::string(Some(x))),
        _ => f64::NAN,
    }
}

/// `a || b` for times: 0 and NaN fall through.
fn first_time(list: &[f64]) -> f64 {
    list.iter().copied().find(|x| *x != 0.0 && !x.is_nan()).unwrap_or(f64::NAN)
}

/// Schedules.list: each schedule with when it is next due and its "when" in words. Err when Node's list throws (a
/// "when" it can't read); the today card then shows no schedules. Node renames a schedules.json it can't parse while
/// reading it (and logs that); Rust reads it as empty and leaves it alone.
pub fn schedules_list(cfg: &Value, m: &Machine, now: f64) -> Result<Vec<Value>, String> {
    let Ok(raw) = std::fs::read(data(cfg).join("schedules.json")) else { return Ok(vec![]) };
    let Ok(mut j) = serde_json::from_str::<Value>(&String::from_utf8_lossy(&raw)) else { return Ok(vec![]) };
    js::normalize(&mut j);
    let list: Vec<Value> = j.get("schedules").and_then(Value::as_array).map(|a| a.iter().filter(|e| truthy(Some(e)) && truthy(e.get("id")) && truthy(e.get("when"))).cloned().collect()).unwrap_or_default();
    let mut out = vec![];
    for e in list {
        let next = if !truthy(e.get("enabled")) || truthy(e.get("done")) {
            None
        } else {
            let anchor = first_time(&[to_ms(m, e.get("lastRun")), to_ms(m, e.get("enabledAt")), to_ms(m, e.get("createdAt")), now]);
            next_after(m, &e["when"], anchor, anchor)?
        };
        let mut o = e.as_object().cloned().unwrap_or_default();
        o.insert("nextDue".into(), json!(next.map(js::iso_time).unwrap_or_default()));
        o.insert("says".into(), json!(describe(&e["when"])));
        out.push(Value::Object(o));
    }
    Ok(out)
}

// ---------------------------------------------------------------- check-ins (checkins.js, checkin-settings.js)

/// cleanCheckins: the check-in settings.
pub fn clean_checkins(v: &Value) -> Value {
    let at = match parse_at(v.get("at")) {
        Some((h, m)) => format!("{h:02}:{m:02}"),
        None => "09:00".into(),
    };
    let hours = js::round(js::number(v.get("hours")));
    let mut checks = Map::new();
    for k in t("checks").as_object().into_iter().flat_map(|o| o.keys()) {
        checks.insert(k.clone(), json!(js::at(v, &["checks", k]) != Some(&Value::Bool(false))));
    }
    let own_raw: Vec<Value> = match v.get("own") {
        Some(Value::Array(a)) if truthy(v.get("own")) => a.clone(),
        Some(x) if truthy(Some(x)) => vec![x.clone()],
        _ => vec![],
    };
    let own: Vec<Value> = own_raw
        .iter()
        .map(|l| js::slice(&js::squash_space(js::trim(&if l.is_null() { String::new() } else { js::string(Some(l)) })), t("ownLen").as_u64().unwrap_or(160) as usize))
        .filter(|l| !l.is_empty())
        .take(t("maxOwn").as_u64().unwrap_or(8) as usize)
        .map(Value::String)
        .collect();
    let how = v.get("how").and_then(Value::as_str).filter(|h| t("how").as_array().is_some_and(|l| l.iter().any(|x| x == *h))).unwrap_or("daily");
    json!({ "enabled": v.get("enabled") == Some(&Value::Bool(true)), "how": how, "at": at, "hours": if (1.0..=24.0).contains(&hours) { js::num(hours) } else { json!(4) }, "checks": checks, "own": own })
}

/// whenOf: the check-in settings as a schedule's "when".
fn when_of(s: &Value) -> Value {
    let w = match s["how"].as_str() {
        Some("hours") => json!({ "type": "interval", "everyMinutes": js::number(s.get("hours")) * 60.0 }),
        Some("weekdays") => json!({ "type": "weekly", "days": [1, 2, 3, 4, 5], "at": s["at"] }),
        _ => json!({ "type": "daily", "at": s["at"] }),
    };
    clean_when(&w).unwrap_or(w)
}

/// CheckIns.view, at `now`. Node also writes the time check-ins were switched on into checkins.json when it finds
/// none (counting from now); Rust counts from now on each call and writes nothing.
pub fn checkins_view(cfg: &Value, m: &Machine, now: f64) -> Value {
    let st = match js::read_json_strict(&data(cfg).join("checkins.json")) {
        Some(v) if truthy(Some(&v)) => v,
        _ => json!({}),
    };
    let s = clean_checkins(cfg.get("checkins").filter(|c| truthy(Some(c))).unwrap_or(&json!({})));
    let next = if s["enabled"] == true {
        let parse = |k: &str| if truthy(st.get(k)) { date_parse(m, &js::string(st.get(k))) } else { f64::NAN };
        let anchor = first_time(&[parse("lastRun"), parse("enabledAt"), now]);
        next_after(m, &when_of(&s), anchor, anchor).ok().flatten()
    } else {
        None
    };
    let mut o = s.as_object().cloned().unwrap_or_default();
    o.insert("says".into(), json!(describe(&when_of(&s))));
    o.insert("next".into(), json!(next.map(js::iso_time).unwrap_or_default()));
    o.insert("last".into(), or(st.get("last"), Value::Null));
    o.insert("ownWaiting".into(), json!(truthy(st.get("ownWaiting"))));
    let labels: Map<String, Value> = t("checks").as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v["label"].clone())).collect();
    o.insert("checkLabels".into(), Value::Object(labels));
    let small = crate::place::session_brains(cfg).into_iter().find(|(k, _)| k == "small").map(|(_, v)| v).unwrap_or(Value::Null);
    let small = if truthy(Some(&small)) { crate::catalog::friendly_name(&crate::catalog::current(cfg), &js::string(Some(&small))) } else { String::new() };
    o.insert("smallBrain".into(), json!(small));
    Value::Object(o)
}

/// GET /api/checkins.
pub fn get_checkins(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(checkins_view(&b.cfg(), &b.machine, js::now_ms()))
}

// ---------------------------------------------------------------- the today card (everyday.js)

/// cleanPlace: a town or city as typed, only letters, numbers, spaces and a little punctuation.
pub fn clean_place(v: Option<&Value>) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    let kept: String = s.chars().filter(|c| js::letter_or_digit(*c) || " ,.'-".contains(*c)).collect();
    js::slice(js::trim(&js::squash_space(&kept)), t("placeMax").as_u64().unwrap_or(60) as usize)
}

/// encodeURIComponent.
fn encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// Number.prototype.toFixed: a tie (a value exactly halfway, as -114.0625 is) goes away from zero, where Rust's
/// formatting would round to even.
pub fn to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() {
        return js::num_text(x);
    }
    let wide = format!("{:.60}", x.abs());
    let frac = wide.split_once('.').map(|(_, f)| f).unwrap_or("");
    let tie = frac.len() > digits && frac.as_bytes()[digits] == b'5' && frac[digits + 1..].bytes().all(|c| c == b'0');
    let mut s = if tie {
        let step = 10f64.powi(digits as i32);
        format!("{:.digits$}", ((x.abs() * step).floor() + 1.0) / step)
    } else {
        format!("{:.digits$}", x.abs())
    };
    if x < 0.0 && s.bytes().any(|c| c.is_ascii_digit() && c != b'0') {
        s.insert(0, '-');
    }
    s
}

/// One weather call: the JSON, or the words Node's error carries (HTTP status, or the fetch failing).
fn weather_get(b: &Brain, url: &str) -> Result<Value, String> {
    let r = b.outside.get(url, &[])?;
    if !(200..300).contains(&r.status) {
        return Err(format!("HTTP {}", r.status));
    }
    serde_json::from_str(&r.body).map_err(|_| "Unexpected token in JSON".to_string())
}

/// weatherFor: today's weather at a place, from open-meteo.com (through `Outside`). Node keeps each place it found in
/// memory and gives each call six seconds in all; Rust looks the place up on each call, with a connect timeout only.
pub fn weather_for(b: &Brain, name: &str) -> Result<Value, String> {
    let g = weather_get(b, &format!("https://geocoding-api.open-meteo.com/v1/search?count=1&format=json&name={}", encode(name)))?;
    let Some(hit) = g.get("results").and_then(|r| r.get(0)).filter(|h| truthy(Some(h))) else {
        return Ok(json!({ "place": name, "error": "I couldn't find that place." }));
    };
    let (lat, lon) = (js::number(hit.get("latitude")), js::number(hit.get("longitude")));
    let label = ["name", "admin1", "country_code"].iter().filter_map(|k| hit.get(*k).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)))).collect::<Vec<_>>().join(", ");
    let fixed = |x: f64| to_fixed(x, 3);
    let f = weather_get(b, &format!("https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=1", fixed(lat), fixed(lon)))?;
    let d = f.get("daily").cloned().unwrap_or(json!({}));
    let n = |k: &str| -> Value {
        match d.get(k).and_then(Value::as_array).and_then(|a| a.first()) {
            Some(x) if js::number(Some(x)).is_finite() => js::num(js::round(js::number(Some(x)))),
            _ => Value::Null,
        }
    };
    let code = n("weather_code");
    let sky = if code.is_null() { json!("") } else { or(t("weatherWords").get(js::string(Some(&code))), json!("")) };
    Ok(json!({ "place": label, "sky": sky, "high": n("temperature_2m_max"), "low": n("temperature_2m_min"), "rain": n("precipitation_probability_max"), "unit": or(js::at(&f, &["daily_units", "temperature_2m_max"]), json!("°C")) }))
}

/// todayCard at `now`: weather (only with a place typed), reminders due today, schedules that run today and what the
/// last check-in found. Err is the 500 Node answers with for a reminders file that isn't a list.
pub fn today_card(b: &Brain, cfg: &Value, now: f64) -> Result<Value, String> {
    let m = &b.machine;
    let today = days::local(m, now as i64);
    let same_day = |ms: f64| {
        let l = days::local(m, ms as i64);
        (l.y, l.mo, l.d) == (today.y, today.mo, today.d)
    };
    let reminders = match js::read_json_strict(&data(cfg).join("reminders.json")) {
        Some(Value::Array(a)) => a,
        Some(v) if truthy(Some(&v)) => return Err("(reminders(...) || []).filter is not a function".into()),
        _ => vec![],
    };
    let mut rem: Vec<(f64, Value)> = reminders
        .into_iter()
        .filter(|r| truthy(Some(r)) && js::number(r.get("at")).is_finite() && same_day(js::number(r.get("at"))))
        .map(|r| {
            let at = js::number(r.get("at"));
            (at, json!({ "text": js::slice(&js::string_or_empty(r.get("text")), 200), "at": js::iso_time(at) }))
        })
        .collect();
    crate::games::js_sort(&mut rem, |a, b| a.0 - b.0);
    let sch: Vec<Value> = schedules_list(cfg, m, now)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| truthy(e.get("enabled")) && truthy(e.get("nextDue")) && same_day(to_ms(m, e.get("nextDue"))))
        .map(|e| json!({ "name": js::slice(&js::string_or_empty(e.get("name")), 80), "at": e["nextDue"] }))
        .collect();
    let last = checkins_view(cfg, m, now)["last"].clone();
    let found: Vec<Value> = last
        .get("found")
        .and_then(Value::as_array)
        .map(|f| {
            f.iter()
                .map(|x| {
                    let v = or(x.get("title"), or(Some(x), json!("")));
                    js::slice(&js::string(Some(&v)), 120)
                })
                .filter(|s| !s.is_empty())
                .take(5)
                .map(Value::String)
                .collect()
        })
        .unwrap_or_default();
    let place = clean_place(cfg.get("todayPlace"));
    let weather = if place.is_empty() {
        Value::Null
    } else {
        weather_for(b, &place).unwrap_or_else(|e| json!({ "place": place, "error": format!("The weather service didn't answer ({}).", js::slice(&e, 60)) }))
    };
    Ok(json!({
        "date": js::iso_time(now),
        "weather": weather,
        "reminders": rem.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "schedules": sch,
        "checkin": if truthy(last.get("at")) { json!({ "at": last["at"], "found": found }) } else { Value::Null },
    }))
}

/// GET /api/everyday/today: the today card, only with "Today card" on.
pub fn get_today(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here();
    }
    let cfg = b.cfg();
    if cfg.get("todayCard") != Some(&Value::Bool(true)) {
        return Reply::ok(json!({ "off": true }));
    }
    match today_card(b, &cfg, js::now_ms()) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(500, &e),
    }
}

/// GET /api/everyday/focus: the focus timer (started by POST, computer_routes.rs). Cut-over: while Node runs, its
/// timer is Node's memory.
pub fn get_focus(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here();
    }
    Reply::ok(crate::computer_routes::focus_view(&b.cfg(), js::now_ms()))
}

/// GET /api/everyday/profiles: Profiles.view. Rust answers only while no people are set up (Brain::may_answer), so the
/// owner is the one in and the list is empty.
pub fn get_profiles(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here();
    }
    let cfg = b.cfg();
    let owner = js::slice(&js::string_or_empty(cfg.get("userName")), 30);
    let lock = crate::safety::lock_on(&cfg);
    Reply::ok(json!({
        "on": cfg.get("profilesOn") == Some(&Value::Bool(true)),
        "ownerName": if owner.is_empty() { "Owner".to_string() } else { owner },
        "lockOn": lock,
        "ownerLocked": lock && js::at(&cfg, &["lock", "encrypt"]) == Some(&Value::Bool(true)),
        "list": [],
        "current": "main",
        "currentPasscode": false,
        "currentCodeAsked": false,
        "currentName": "",
        "guest": false,
        "max": t("maxProfiles"),
        "minLength": crate::voice::tables()["safety"]["lockMinLen"],
    }))
}

/// receipts.js loadSheet: the rows of the spending sheet, opened with Bob's locked box. A missing sheet is empty; one
/// the box can't open is Node's 500 (never read as empty). Err is the answer to give.
pub(crate) fn load_sheet(b: &Brain, cfg: &Value) -> Result<Vec<Value>, Reply> {
    let file = data(cfg).join("spending.json");
    if !file.exists() {
        return Ok(vec![]);
    }
    let not_ported = |what: &str| Err(Reply::err(501, &format!("not ported yet: a spending sheet {what}")));
    // JSON.parse(fs.readFileSync(file, 'utf8')): a byte-order mark or a file that isn't JSON throws Node's SyntaxError.
    let Some(raw) = js::read_json_strict(&file) else { return not_ported("that isn't JSON (Node's SyntaxError words)") };
    if raw.is_null() {
        return Err(Reply::err(500, "Cannot read properties of null (reading 'sheet')"));
    }
    let sheet = raw.get("sheet").filter(|v| truthy(Some(v)));
    let text = match sheet {
        None => return Ok(vec![]),
        Some(Value::String(v)) => b.locked_box().open(v),
        Some(_) => return not_ported("saved in a shape Bob doesn't write"),
    };
    if text.is_empty() {
        return Err(Reply::err(500, "The spending sheet is locked with a key this Bob doesn't have."));
    }
    let Ok(mut rows) = serde_json::from_str::<Value>(&text) else { return not_ported("whose words aren't JSON (Node's SyntaxError words)") };
    js::normalize(&mut rows);
    match rows {
        Value::Array(a) => Ok(a),
        _ => not_ported("that isn't a list"),
    }
}

/// `${v}` in a template: undefined and null as words.
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(x) => js::string(Some(x)),
    }
}

/// receipts.js totals: per month and currency, and per category this month (the month in UTC, as toISOString
/// gives it). `(sum || 0) + r.total` is JavaScript's +: a total saved as text is joined on, then read as a number.
fn sheet_totals(rows: &[Value], now: f64) -> Result<Value, Reply> {
    let month = js::slice(&js::iso_time(now), 7);
    let (mut by_month, mut by_cat) = (Map::new(), Map::new());
    let add = |m: &mut Map<String, Value>, k: String, total: Option<&Value>| {
        let prev = m.get(&k).filter(|v| truthy(Some(v))).map(|v| js::number(Some(v))).unwrap_or(0.0);
        let sum = match total {
            Some(Value::String(t)) => js::str_number(&format!("{}{t}", js::num_text(prev))),
            Some(Value::Array(_) | Value::Object(_)) => f64::NAN,
            x => prev + js::number(x),
        };
        m.insert(k, js::num(js::round(sum * 100.0) / 100.0));
    };
    for r in rows {
        if r.is_null() {
            return Err(Reply::err(500, "Cannot read properties of null (reading 'date')"));
        }
        let m = match r.get("date") {
            Some(Value::String(d)) => js::slice(d, 7),
            None => return Err(Reply::err(500, "Cannot read properties of undefined (reading 'slice')")),
            Some(Value::Null) => return Err(Reply::err(500, "Cannot read properties of null (reading 'slice')")),
            Some(Value::Array(_)) => return Err(Reply::err(501, "not ported yet: a spending line dated with a list")),
            Some(_) => return Err(Reply::err(500, "r.date.slice is not a function")),
        };
        add(&mut by_month, format!("{m} {}", tpl(r.get("currency"))), r.get("total"));
        if m == month {
            add(&mut by_cat, format!("{} {}", tpl(r.get("category")), tpl(r.get("currency"))), r.get("total"));
        }
    }
    Ok(json!({ "month": month, "byMonth": by_month, "byCat": by_cat }))
}

/// GET /api/everyday/spending: the spending sheet (its newest 500 lines) and its totals, opened with Bob's locked box.
pub fn get_spending(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here();
    }
    let cfg = b.cfg();
    let rows = match load_sheet(b, &cfg) {
        Ok(r) => r,
        Err(r) => return r,
    };
    let totals = match sheet_totals(&rows, js::now_ms()) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let mut o = Map::new();
    o.insert("on".into(), json!(cfg.get("receipts") == Some(&Value::Bool(true))));
    o.insert("rows".into(), json!(rows.iter().take(500).cloned().collect::<Vec<_>>()));
    o.insert("count".into(), json!(rows.len()));
    for (k, v) in totals.as_object().into_iter().flatten() {
        o.insert(k.clone(), v.clone());
    }
    Reply::ok(Value::Object(o))
}

/// receipts.js cell: a cell for a spreadsheet. Text that starts with = + - @, a tab or a return gets a ' in front, so a
/// spreadsheet never runs it; quotes, commas and line ends are quoted.
fn csv_cell(v: &Value) -> String {
    let mut s = match v {
        Value::Null => String::new(),
        x => js::string(Some(x)),
    };
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        s = format!("'{s}");
    }
    if s.contains(['"', ',', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// receipts.js toCsv: the sheet as a plain copy, Windows line ends. Err is Node's TypeError for a row it can't write (a
/// total that isn't a number).
pub fn to_csv(rows: &[Value]) -> Result<String, String> {
    let mut lines = vec!["Date,Shop,Total,Currency,Category,Note".to_string()];
    for r in rows {
        if r.is_null() {
            return Err("Cannot read properties of null (reading 'date')".into());
        }
        let empty = serde_json::Map::new();
        let o = r.as_object().unwrap_or(&empty);
        let total = match o.get("total") {
            Some(Value::Number(n)) => to_fixed(n.as_f64().unwrap_or(f64::NAN), 2),
            None => return Err("Cannot read properties of undefined (reading 'toFixed')".into()),
            Some(Value::Null) => return Err("Cannot read properties of null (reading 'toFixed')".into()),
            Some(_) => return Err("r.total.toFixed is not a function".into()),
        };
        let cell = |k: &str| o.get(k).map(csv_cell).unwrap_or_default();
        lines.push([cell("date"), cell("shop"), csv_cell(&json!(total)), cell("currency"), cell("category"), cell("note")].join(","));
    }
    Ok(lines.join("\r\n") + "\r\n")
}

/// GET /api/everyday/spending.csv: a plain copy of the sheet for a spreadsheet, saved by the person's click, with a
/// byte-order mark so spreadsheets read it as UTF-8.
pub fn get_spending_csv(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_here();
    }
    let cfg = b.cfg();
    let rows = match load_sheet(b, &cfg) {
        Ok(r) => r,
        Err(r) => return r,
    };
    match to_csv(&rows) {
        Ok(csv) => Reply::bytes_with_head(200, "text/csv; charset=utf-8", format!("\u{feff}{csv}").into_bytes(), &[("content-disposition", "attachment; filename=\"spending.csv\""), ("cache-control", "no-store")]),
        Err(e) => Reply::err(500, &e),
    }
}

// ---------------------------------------------------------------- weekly stats (weekly.js)

/// Weekly.view at `now`: the last 7 days and the 7 before, per brain. None when the "timeZone" setting is a zone Rust
/// can't work out dates in yet (see days::zone_offset).
pub fn weekly_view(cfg: &Value, m: &Machine, now: f64) -> Option<Value> {
    let zone = js::string_or_empty(cfg.get("timeZone"));
    let raw = std::fs::read(data(cfg).join("weekly.json")).ok().and_then(|t| {
        let t = String::from_utf8_lossy(&t).into_owned();
        let mut v: Value = serde_json::from_str(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()?;
        js::normalize(&mut v);
        Some(v)
    });
    let d = raw.filter(|d| truthy(d.get("days"))).unwrap_or_else(|| json!({ "days": {} }));
    let cat = crate::catalog::current(cfg);
    let sum = |from: i64, to: i64| -> Option<Value> {
        let (mut chats, mut jobs, mut words, mut secs, mut n) = (0.0, 0.0, 0.0, 0.0, 0);
        let mut brains: Vec<(String, Map<String, Value>)> = vec![];
        for i in from..to {
            let day = days::day_in(m, &zone, now as i64 - i * 86_400_000)?;
            let Some(r) = d["days"].get(&day).filter(|r| truthy(Some(r))) else { continue };
            n += 1;
            chats += r.get("chats").and_then(Value::as_array).map(|a| a.len() as f64).unwrap_or(f64::NAN);
            jobs += js::number(r.get("jobs"));
            words += js::number(r.get("words"));
            secs += js::number(r.get("secs"));
            for (id, x) in r.get("brains").and_then(Value::as_object).into_iter().flatten() {
                let pos = match brains.iter().position(|(k, _)| k == id) {
                    Some(p) => p,
                    None => {
                        let mut o = Map::new();
                        o.insert("name".into(), json!(crate::catalog::friendly_name(&cat, id)));
                        for k in ["jobs", "words", "secs"] {
                            o.insert(k.into(), json!(0));
                        }
                        brains.push((id.clone(), o));
                        brains.len() - 1
                    }
                };
                for k in ["jobs", "words", "secs"] {
                    let v = js::number(brains[pos].1.get(k)) + js::number(x.get(k));
                    brains[pos].1.insert(k.into(), js::num(v));
                }
            }
        }
        let mut list: Vec<Value> = brains.into_iter().map(|(_, o)| Value::Object(o)).collect();
        crate::games::js_sort(&mut list, |a, b| js::number(b.get("secs")) - js::number(a.get("secs")));
        Some(json!({ "chats": js::num(chats), "jobs": js::num(jobs), "words": js::num(words), "secs": js::num(secs), "days": n, "brains": list }))
    };
    let mut keys: Vec<&String> = d["days"].as_object().map(|o| o.keys().collect()).unwrap_or_default();
    keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    Some(json!({ "on": cfg.get("weeklyReport") == Some(&Value::Bool(true)), "week": sum(0, 7)?, "before": sum(7, 14)?, "since": keys.first().map(|k| k.as_str()).unwrap_or("") }))
}

/// GET /api/weekly.
pub fn get_weekly(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    match weekly_view(&cfg, &b.machine, js::now_ms()) {
        Some(v) => Reply::ok(v),
        None => Reply::err(501, &format!("not ported yet: dates in the {} time zone", js::string_or_empty(cfg.get("timeZone")))),
    }
}

/// The folder Bob keeps his files in, for tests.
#[cfg(test)]
fn home_with(files: &[(&str, &str)]) -> (PathBuf, Value) {
    let dir = std::env::temp_dir().join(format!("ls-everyday-{}-{}", std::process::id(), js::now_ms() as u64 ^ files.len() as u64));
    for (f, text) in files {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let cfg = json!({ "dataDir": dir.to_string_lossy() });
    (dir, cfg)
}

#[cfg(test)]
fn gone(p: &std::path::Path) {
    let _ = std::fs::remove_dir_all(p);
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-03-02T10:00:00Z, a Monday.
    const NOW: f64 = 1_772_445_600_000.0;

    fn calgary() -> Machine {
        let mut m = Machine::test();
        m.time_zone = "America/Edmonton".into();
        m.local_offset = |_| -420;
        m
    }

    #[test]
    fn whens_are_cleaned_and_described_as_node_does() {
        assert_eq!(clean_when(&json!({ "type": "Weekly", "at": "7:05", "days": [5, "1", 1, 9, 2.5] })).unwrap(), json!({ "type": "weekly", "at": "07:05", "days": [1, 5] }));
        assert_eq!(clean_when(&json!({ "type": "once", "at": "09:00", "date": "2026-02-30" })).unwrap_err(), "The date should look like 2026-11-09.");
        assert_eq!(clean_when(&json!({ "type": "interval", "everyMinutes": 4 })).unwrap_err(), "Every so many minutes needs at least 5 minutes.");
        assert_eq!(describe(&json!({ "type": "interval", "everyMinutes": 2880 })), "every 2 days");
        assert_eq!(describe(&json!({ "type": "interval", "everyMinutes": 90 })), "every 90 minutes");
        assert_eq!(describe(&json!({ "type": "weekly", "days": [1, 2, 3, 4, 5], "at": "09:00" })), "every weekday at 09:00");
        assert_eq!(describe(&json!({ "type": "weekly", "days": [0, 3, 6], "at": "09:00" })), "every Sunday, Wednesday and Saturday at 09:00");
    }

    #[test]
    fn the_next_time_is_on_the_computers_own_clock() {
        let m = calgary();
        // 10:00 UTC is 03:00 in Calgary: today's 09:00 there is 16:00 UTC.
        let daily = json!({ "type": "daily", "at": "09:00" });
        assert_eq!(next_after(&m, &daily, NOW, NOW).unwrap().map(js::iso_time).as_deref(), Some("2026-03-02T16:00:00.000Z"));
        // Weekly on Sundays only: the next Sunday in Calgary.
        let sundays = json!({ "type": "weekly", "days": [0], "at": "09:00" });
        assert_eq!(next_after(&m, &sundays, NOW, NOW).unwrap().map(js::iso_time).as_deref(), Some("2026-03-08T16:00:00.000Z"));
        let once = json!({ "type": "once", "date": "2026-03-01", "at": "09:00" });
        assert_eq!(next_after(&m, &once, NOW, NOW).unwrap(), None);
        assert!(next_after(&m, &json!({ "type": "daily" }), NOW, NOW).is_err());
    }

    #[test]
    fn times_parse_like_date_parse() {
        let m = calgary();
        assert_eq!(date_parse(&m, "2026-03-02T10:00:00.000Z"), NOW);
        assert_eq!(date_parse(&m, "2026-03-02T03:00:00-07:00"), NOW);
        assert_eq!(date_parse(&m, "2026-03-02T03:00"), NOW);
        assert_eq!(date_parse(&m, "2026-03-02"), NOW - 10.0 * 3_600_000.0);
        assert!(date_parse(&m, "yesterday").is_nan());
    }

    #[test]
    fn the_today_card_reads_the_day_on_this_computer() {
        let rem = r#"[{"text":"late","at":1772496000000},{"text":"early","at":1772438400000},{"text":"tomorrow","at":1772524800000},null]"#;
        let sch = r#"{"schedules":[{"id":"a","name":"Backup","enabled":true,"when":{"type":"daily","at":"21:00"},"createdAt":"2026-03-02T05:00:00Z"},{"id":"b","name":"Off","enabled":false,"when":{"type":"daily","at":"09:00"}}]}"#;
        let ck = r#"{"last":{"at":"2026-03-02T09:00:00Z","found":[{"title":"A download stopped"},"Disk low",""]}}"#;
        let (dir, mut cfg) = home_with(&[("reminders.json", rem), ("schedules.json", sch), ("checkins.json", ck)]);
        cfg["todayPlace"] = json!("Calgary!");
        let b = Brain::with_machine(crate::Home::new(dir.join("config.json"), Some(dir.clone()), &json!({})), calgary());
        struct Fake;
        impl crate::outside::Outside for Fake {
            fn run(&self, _: &str, _: &[String], _: std::time::Duration) -> Option<String> {
                None
            }
            fn get(&self, url: &str, _: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
                let body = if url.contains("geocoding") {
                    assert!(url.ends_with("name=Calgary"));
                    r#"{"results":[{"name":"Calgary","admin1":"Alberta","country_code":"CA","latitude":51.05,"longitude":-114.0625}]}"#
                } else {
                    assert!(url.contains("latitude=51.050&longitude=-114.063"), "{url}");
                    r#"{"daily":{"weather_code":[3],"temperature_2m_max":[4.5],"temperature_2m_min":[-6.5],"precipitation_probability_max":[null]},"daily_units":{"temperature_2m_max":"°C"}}"#
                };
                Ok(crate::outside::WebReply { status: 200, body: body.into() })
            }
        }
        let b = Brain { outside: std::sync::Arc::new(Fake), ..b };
        let card = today_card(&b, &cfg, NOW).unwrap();
        gone(&dir);
        assert_eq!(card["reminders"], json!([{ "text": "early", "at": "2026-03-02T08:00:00.000Z" }, { "text": "late", "at": "2026-03-03T00:00:00.000Z" }]));
        assert_eq!(card["schedules"], json!([{ "name": "Backup", "at": "2026-03-03T04:00:00.000Z" }]));
        assert_eq!(card["checkin"], json!({ "at": "2026-03-02T09:00:00Z", "found": ["A download stopped", "Disk low"] }));
        assert_eq!(card["weather"], json!({ "place": "Calgary, Alberta, CA", "sky": "cloudy", "high": 5, "low": -6, "rain": 0, "unit": "°C" }));
    }

    #[test]
    fn weekly_days_follow_the_zone_setting() {
        let days = r#"{"days":{"2026-03-02":{"chats":["a","b"],"jobs":3,"words":40,"secs":12,"brains":{"x":{"jobs":3,"words":40,"secs":12}}},"2026-03-01":{"chats":["c"],"jobs":1,"words":5,"secs":2,"brains":{"y":{"jobs":1,"words":5,"secs":20}}},"2026-02-20":{"chats":[],"jobs":2,"words":0,"secs":1,"brains":{}}}}"#;
        let (dir, mut cfg) = home_with(&[("weekly.json", days)]);
        cfg["timeZone"] = json!("America/Edmonton");
        let v = weekly_view(&cfg, &calgary(), NOW).unwrap();
        cfg["timeZone"] = json!("Europe/Berlin");
        assert!(weekly_view(&cfg, &calgary(), NOW).is_none());
        gone(&dir);
        // 03:00 on the 2nd in Calgary: the week is the 24th of February to the 2nd of March.
        assert_eq!(v["week"]["days"], 2);
        assert_eq!(v["week"]["jobs"], 4);
        assert_eq!(v["week"]["brains"][0]["name"], "y");
        assert_eq!(v["before"]["days"], 1);
        assert_eq!(v["since"], "2026-02-20");
    }
}
