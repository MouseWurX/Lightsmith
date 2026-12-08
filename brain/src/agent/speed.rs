// Reply speed: what one request to a brain cost, read from what the engine already sends at the end of a streamed
// reply (llama-server's `timings`) and two clocks the turn already has (when it asked, when the reply ended). Nothing
// here asks the engine for anything more, so measuring costs no speed.
//
// llama-server's timings (tools/server, `result_timings`):
//   prompt_n      tokens of the prompt the engine had to read this time (the cached part is not in it)
//   prompt_ms     time spent reading them
//   cache_n       prompt tokens taken from the slot's cache instead of read again
//   predicted_n   tokens written
//   predicted_ms  time spent writing them
//   draft_n, draft_n_accepted   guesses made and kept, only when a draft model or MTP is on
// Every one of them can be missing: an older engine, a model family or a cloud service that doesn't report it. A
// missing number stays missing (null, "not reported"); it is never shown as 0, which would read as a measurement.
//
// Rates are worked out from the counts and times (tokens / ms), not taken from `*_per_second`, so a turn's total is
// a true total (all tokens over all time) and not an average of averages; `*_per_second` is used only when the
// counts or times are missing.

use serde_json::{json, Value};

/// One request's speed. Times in milliseconds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    pub model: String,
    /// Prompt tokens read this time (cache misses).
    pub read: Option<u64>,
    pub read_ms: Option<f64>,
    /// Prompt tokens reused from the cache.
    pub cached: Option<u64>,
    /// Tokens written.
    pub wrote: Option<u64>,
    pub write_ms: Option<f64>,
    /// The engine's own rates, used only when counts or times are missing.
    pub read_rate: Option<f64>,
    pub write_rate: Option<f64>,
    pub drafted: Option<u64>,
    pub accepted: Option<u64>,
    /// From sending the request to the end of the reply, as the app saw it.
    pub wall_ms: f64,
    /// From sending the request to the first words the app received (None when nothing came).
    pub first_seen_ms: Option<f64>,
}

fn count(t: &Value, k: &str) -> Option<u64> {
    let v = t.get(k)?;
    v.as_u64().or_else(|| v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).map(|x| x.round() as u64))
}

fn ms(t: &Value, k: &str) -> Option<f64> {
    t.get(k).and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0)
}

fn rate(t: &Value, k: &str) -> Option<f64> {
    t.get(k).and_then(Value::as_f64).filter(|x| x.is_finite() && *x > 0.0)
}

impl Request {
    /// One request, from the engine's timings (None or any shape when it sent none) and the app's clocks.
    pub fn read(model: &str, timings: Option<&Value>, wall_ms: f64, first_seen_ms: Option<f64>) -> Request {
        let t = timings.filter(|t| t.is_object()).cloned().unwrap_or(Value::Null);
        Request {
            model: model.to_string(),
            read: count(&t, "prompt_n"),
            read_ms: ms(&t, "prompt_ms"),
            cached: count(&t, "cache_n"),
            wrote: count(&t, "predicted_n"),
            write_ms: ms(&t, "predicted_ms"),
            read_rate: rate(&t, "prompt_per_second"),
            write_rate: rate(&t, "predicted_per_second"),
            drafted: count(&t, "draft_n").filter(|n| *n > 0),
            accepted: count(&t, "draft_n_accepted"),
            wall_ms: wall_ms.max(0.0),
            first_seen_ms,
        }
    }

    /// Whether the engine said anything about its own work.
    pub fn reported(&self) -> bool {
        self.read.is_some() || self.wrote.is_some() || self.read_rate.is_some() || self.write_rate.is_some()
    }

    /// Time to the first token the engine wrote, thinking included. From the engine's own times when it gave them
    /// (everything before writing, plus one token's worth of writing), so a model that thinks first is not counted
    /// as slow to start; else when the app first saw words.
    pub fn first_token_ms(&self) -> Option<f64> {
        if let (Some(w), Some(n)) = (self.write_ms, self.wrote.filter(|n| *n > 0)) {
            let before = (self.wall_ms - w).max(self.read_ms.unwrap_or(0.0));
            return Some(before + w / n as f64);
        }
        self.first_seen_ms
    }

    /// Time the request spent outside the engine's reading and writing: connecting, waiting for a free slot,
    /// sending and receiving. None when the engine gave no times.
    pub fn overhead_ms(&self) -> Option<f64> {
        let (r, w) = (self.read_ms?, self.write_ms?);
        Some((self.wall_ms - r - w).max(0.0))
    }

    pub fn to_json(&self) -> Value {
        let mut t = Total::default();
        t.add(self);
        let mut v = t.to_json();
        v["model"] = json!(self.model);
        v
    }
}

/// A turn's requests added up. Rates are all tokens over all time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Total {
    pub requests: u64,
    pub reported: u64,
    read: Option<u64>,
    read_ms: Option<f64>,
    /// Tokens read that came with a reading time.
    read_timed: u64,
    /// Reading speed from the engine's own rates, weighted by tokens, when times are missing.
    read_rate_tokens: (f64, f64),
    cached: Option<u64>,
    wrote: Option<u64>,
    write_ms: Option<f64>,
    wrote_timed: u64,
    write_rate_tokens: (f64, f64),
    drafted: Option<u64>,
    accepted: Option<u64>,
    wall_ms: f64,
    first_token_ms: Option<f64>,
    overhead_ms: Option<f64>,
}

fn plus_u(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (None, None) => None,
        _ => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    }
}

fn plus_f(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (None, None) => None,
        _ => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn num(x: Option<f64>) -> Value {
    x.filter(|x| x.is_finite()).map(|x| json!(round1(x))).unwrap_or(Value::Null)
}

impl Total {
    pub fn add(&mut self, r: &Request) {
        self.requests += 1;
        if r.reported() {
            self.reported += 1;
        }
        // Counts and times only add up when both are there; a count with no time goes to the rate-weighted sums.
        match (r.read, r.read_ms) {
            (Some(n), Some(m)) => {
                self.read = plus_u(self.read, Some(n));
                self.read_ms = plus_f(self.read_ms, Some(m));
                self.read_timed += n;
            }
            (n, _) => {
                self.read = plus_u(self.read, n);
                if let (Some(n), Some(rt)) = (n, r.read_rate) {
                    self.read_rate_tokens.0 += n as f64;
                    self.read_rate_tokens.1 += n as f64 / rt;
                }
            }
        }
        match (r.wrote, r.write_ms) {
            (Some(n), Some(m)) => {
                self.wrote = plus_u(self.wrote, Some(n));
                self.write_ms = plus_f(self.write_ms, Some(m));
                self.wrote_timed += n;
            }
            (n, _) => {
                self.wrote = plus_u(self.wrote, n);
                if let (Some(n), Some(rt)) = (n, r.write_rate) {
                    self.write_rate_tokens.0 += n as f64;
                    self.write_rate_tokens.1 += n as f64 / rt;
                }
            }
        }
        self.cached = plus_u(self.cached, r.cached);
        if r.drafted.is_some() {
            self.drafted = plus_u(self.drafted, r.drafted);
            self.accepted = plus_u(self.accepted, Some(r.accepted.unwrap_or(0)));
        }
        if self.requests == 1 {
            self.first_token_ms = r.first_token_ms();
        }
        self.wall_ms += r.wall_ms;
        self.overhead_ms = plus_f(self.overhead_ms, r.overhead_ms());
    }

    fn timed_read(&self) -> (f64, f64) {
        let (mut n, mut s) = self.read_rate_tokens;
        if let Some(m) = self.read_ms {
            if self.read_timed > 0 && m > 0.0 {
                n += self.read_timed as f64;
                s += m / 1000.0;
            }
        }
        (n, s)
    }

    fn timed_write(&self) -> (f64, f64) {
        let (mut n, mut s) = self.write_rate_tokens;
        if let Some(m) = self.write_ms {
            if self.wrote_timed > 0 && m > 0.0 {
                n += self.wrote_timed as f64;
                s += m / 1000.0;
            }
        }
        (n, s)
    }

    /// Prompt tokens read a second.
    pub fn read_tps(&self) -> Option<f64> {
        let (n, s) = self.timed_read();
        (n > 0.0 && s > 0.0).then(|| n / s)
    }

    /// Tokens written a second.
    pub fn write_tps(&self) -> Option<f64> {
        let (n, s) = self.timed_write();
        (n > 0.0 && s > 0.0).then(|| n / s)
    }

    /// Share of the prompt taken from the cache, 0 to 100. None when the engine doesn't report its cache.
    pub fn cache_pct(&self) -> Option<f64> {
        let c = self.cached?;
        let all = c + self.read.unwrap_or(0);
        (all > 0).then(|| 100.0 * c as f64 / all as f64)
    }

    /// Share of guesses kept, 0 to 100. None when no draft model or MTP ran.
    pub fn accept_pct(&self) -> Option<f64> {
        let d = self.drafted.filter(|d| *d > 0)?;
        Some(100.0 * self.accepted.unwrap_or(0) as f64 / d as f64)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "requests": self.requests,
            "reported": self.reported,
            "readTokens": self.read,
            "cachedTokens": self.cached,
            "wroteTokens": self.wrote,
            "readMs": num(self.read_ms),
            "writeMs": num(self.write_ms),
            "readTps": num(self.read_tps()),
            "writeTps": num(self.write_tps()),
            "cachePct": num(self.cache_pct()),
            "drafted": self.drafted,
            "accepted": self.accepted.filter(|_| self.drafted.is_some()),
            "acceptPct": num(self.accept_pct()),
            "firstTokenMs": num(self.first_token_ms),
            "wallMs": num(Some(self.wall_ms)),
            "overheadMs": num(self.overhead_ms),
        })
    }
}

/// A turn's speed as saved with its answer and sent in the `reply-speed` event: the total and each request.
pub fn turn(requests: &[Request]) -> Option<Value> {
    if requests.is_empty() {
        return None;
    }
    let mut t = Total::default();
    for r in requests {
        t.add(r);
    }
    Some(json!({ "total": t.to_json(), "requests": requests.iter().map(Request::to_json).collect::<Vec<_>>() }))
}

// ---------------------------------------------------------------- Speed history (speed-log.json)

/// Days kept in the speed history.
pub const KEEP_DAYS: i64 = 90;

/// The speed history with one more reply in it: per day, brain and engine, the sum of writing speeds and the count
/// (the rows speed.rs `speed_series` reads). Rows older than KEEP_DAYS go. `day` is "YYYY-MM-DD".
pub fn log_row(rows: Vec<Value>, day: &str, model: &str, engine: &str, write_tps: f64, oldest_day: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = rows.into_iter().filter(|r| r["day"].as_str().is_some_and(|d| d >= oldest_day)).collect();
    if !(write_tps.is_finite() && write_tps > 0.0) || model.is_empty() {
        return rows;
    }
    let found = rows.iter_mut().find(|r| r["day"] == day && r["model"] == model && r["engine"].as_str().unwrap_or("") == engine);
    match found {
        Some(r) => {
            r["sum"] = json!(round1(r["sum"].as_f64().unwrap_or(0.0) + write_tps));
            r["n"] = json!(r["n"].as_u64().unwrap_or(0) + 1);
        }
        None => rows.push(json!({ "day": day, "model": model, "engine": engine, "sum": round1(write_tps), "n": 1 })),
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn llama(prompt_n: u64, prompt_ms: f64, cache_n: u64, predicted_n: u64, predicted_ms: f64) -> Value {
        json!({
            "prompt_n": prompt_n, "prompt_ms": prompt_ms, "cache_n": cache_n,
            "prompt_per_second": prompt_n as f64 * 1000.0 / prompt_ms,
            "predicted_n": predicted_n, "predicted_ms": predicted_ms,
            "predicted_per_second": predicted_n as f64 * 1000.0 / predicted_ms,
        })
    }

    #[test]
    fn one_request_reads_the_engines_numbers() {
        let r = Request::read("qwen", Some(&llama(2000, 1000.0, 6000, 100, 2000.0)), 3050.0, Some(1200.0));
        let v = r.to_json();
        assert_eq!(v["readTps"], json!(2000.0));
        assert_eq!(v["writeTps"], json!(50.0));
        assert_eq!(v["cachePct"], json!(75.0));
        // Everything before writing (3050 - 2000), plus one token of writing (20 ms).
        assert_eq!(v["firstTokenMs"], json!(1070.0));
        assert_eq!(v["overheadMs"], json!(50.0));
        assert_eq!(v["acceptPct"], Value::Null);
        assert_eq!(v["model"], "qwen");
    }

    #[test]
    fn missing_numbers_stay_missing_never_zero() {
        // A model family or engine that reports only speeds, no cache, no drafts.
        let t = json!({ "predicted_per_second": 40.0, "predicted_n": 80 });
        let v = Request::read("odd", Some(&t), 2500.0, Some(400.0)).to_json();
        assert_eq!(v["writeTps"], json!(40.0));
        assert_eq!(v["readTps"], Value::Null);
        assert_eq!(v["cachePct"], Value::Null);
        assert_eq!(v["cachedTokens"], Value::Null);
        assert_eq!(v["acceptPct"], Value::Null);
        assert_eq!(v["overheadMs"], Value::Null);
        // No writing time: the first words the app saw.
        assert_eq!(v["firstTokenMs"], json!(400.0));
    }

    #[test]
    fn a_cloud_reply_has_only_the_apps_clocks() {
        let r = Request::read("cloud:deepseek", None, 4200.0, Some(900.0));
        assert!(!r.reported());
        let v = turn(&[r]).unwrap();
        assert_eq!(v["total"]["reported"], 0);
        assert_eq!(v["total"]["writeTps"], Value::Null);
        assert_eq!(v["total"]["firstTokenMs"], json!(900.0));
        assert_eq!(v["total"]["wallMs"], json!(4200.0));
        // Junk in place of timings is the same as none.
        assert_eq!(Request::read("x", Some(&json!("junk")), 1.0, None).reported(), false);
        assert_eq!(Request::read("x", Some(&json!({ "prompt_ms": -5, "predicted_n": "a" })), 1.0, None).reported(), false);
    }

    #[test]
    fn a_turn_adds_tokens_and_time_not_averages() {
        // A slow long read and a fast short one: the total is all tokens over all time (4100 / 2.1 s), not the
        // average of the two rates.
        let a = Request::read("m", Some(&llama(4000, 2000.0, 0, 50, 1000.0)), 3100.0, None);
        let b = Request::read("m", Some(&llama(100, 100.0, 4050, 150, 3000.0)), 3200.0, None);
        let v = turn(&[a.clone(), b]).unwrap();
        let t = &v["total"];
        assert_eq!(t["requests"], 2);
        assert_eq!(t["readTps"], json!(round1(4100.0 / 2.1)));
        assert_eq!(t["writeTps"], json!(50.0));
        assert_eq!(t["cachePct"], json!(round1(100.0 * 4050.0 / 8150.0)));
        // The turn's first token is the first request's.
        assert_eq!(t["firstTokenMs"], a.to_json()["firstTokenMs"]);
        assert_eq!(t["wallMs"], json!(6300.0));
        assert_eq!(v["requests"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn guesses_kept_when_a_draft_or_mtp_runs() {
        let mut t = llama(10, 10.0, 0, 120, 1000.0);
        t["draft_n"] = json!(100);
        t["draft_n_accepted"] = json!(72);
        let v = Request::read("m", Some(&t), 1100.0, None).to_json();
        assert_eq!(v["acceptPct"], json!(72.0));
        assert_eq!(v["drafted"], 100);
        assert_eq!(v["accepted"], 72);
        // draft_n of 0 means no guessing ran: not "0% kept".
        let mut z = llama(10, 10.0, 0, 120, 1000.0);
        z["draft_n"] = json!(0);
        z["draft_n_accepted"] = json!(0);
        assert_eq!(Request::read("m", Some(&z), 1100.0, None).to_json()["acceptPct"], Value::Null);
    }

    #[test]
    fn a_full_cache_hit_reads_nothing_new() {
        // The whole prompt was in the cache: nothing read, so no reading speed, and the cache share is 100%.
        let t = json!({ "prompt_n": 0, "prompt_ms": 0.0, "cache_n": 900, "predicted_n": 10, "predicted_ms": 200.0 });
        let v = Request::read("m", Some(&t), 260.0, None).to_json();
        assert_eq!(v["readTps"], Value::Null);
        assert_eq!(v["cachePct"], json!(100.0));
        assert_eq!(v["writeTps"], json!(50.0));
    }

    #[test]
    fn speed_history_adds_up_per_day_brain_and_engine() {
        let rows = log_row(vec![], "2026-12-07", "qwen", "", 40.0, "2026-09-08");
        let rows = log_row(rows, "2026-12-07", "qwen", "", 50.0, "2026-09-08");
        let rows = log_row(rows, "2026-12-07", "gemma", "", 30.0, "2026-09-08");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], json!({ "day": "2026-12-07", "model": "qwen", "engine": "", "sum": 90.0, "n": 2 }));
        // Old days go; a reply with no writing speed adds nothing.
        let old = vec![json!({ "day": "2026-01-01", "model": "qwen", "engine": "", "sum": 1.0, "n": 1 })];
        assert!(log_row(old, "2026-12-07", "qwen", "", f64::NAN, "2026-09-08").is_empty());
        // The rows read back as the Speed history graph reads them.
        let s = crate::speed::speed_series(&rows);
        assert_eq!(s[0]["points"][0]["avg"].as_f64(), Some(45.0));
    }
}
