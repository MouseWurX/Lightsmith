// The conductor's memory ladder (Dec 2 2026, the owner: "the ram guard should just rework the system to free up space",
// "protect the model so it can operate, make it work efficiently"). It replaces killing llama-server when free RAM runs
// low: on the desktop three of the four Nov 24 35B "crashes" were a test watchdog stopping the engine under 500 MB free while
// downloads ran and another program held 10 GB. The engine is never stopped here. Instead the conductor gives memory
// back one rung at a time through POST /context, with the brain kept loaded, and climbs back up once memory is free.
//
// Rungs, cheapest first. Every one is lossless (the same words; at worst a chat is read again):
//   1 background  our own background work pauses (downloads, warm-ups); the app does it on Action::PauseBackground
//   2 prompt cache  the engine's RAM cache of chats shrinks 1 GiB at a time, down to none (Lamplight 0278,
//                   cache_ram_mib; it was 8 GiB unless told, and full in every 35B run we logged: 0.13-1.07 GiB a chat)
//   3 trim        mapped weight pages leave the working set and come back from the file when touched (Lamplight 0201)
//   4 mask        the attention mask is built on the card, so its pinned RAM copy goes (Lamplight 0025, up to ~2 GiB)
//   5 reader      the picture reader goes out (~0.86 GiB); the next picture brings it back
//   6 guesser     the draft brain goes out
//   7 context     the context shrinks to the chat plus room for the answer, when the app has told the chat's length
//   8 pause       nothing is left to give: new replies wait and the owner is told what is short. Never a kill.
// The step size is not a rung: its RAM-side buffer is 18-119 MiB in every log we have, so it frees almost nothing here.
//
// Thresholds follow the computer's RAM. On 32 GB: shed under ~2.9 GB free, one rung every 5 s; critical under ~800 MB,
// one rung a second; back up one rung after 60 s over ~3.9 GB. Off unless engineTuning.memoryLadder is true.
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const MIB: f64 = 1048576.0;
/// The prompt cache's size when the engine was not told one (upstream's --cache-ram default).
pub const CACHE_DEFAULT_MIB: i64 = 8192;
/// How much the prompt cache shrinks or grows per rung.
pub const CACHE_STEP_MIB: i64 = 1024;
/// Room left for the answer on top of the chat when the context is fitted.
pub const CTX_ROOM: u64 = 4096;
/// The smallest context the ladder fits to.
pub const CTX_MIN: u64 = 8192;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub shed_mib: f64,
    pub critical_mib: f64,
    pub recover_mib: f64,
    pub shed_gap: Duration,
    pub critical_gap: Duration,
    pub recover_hold: Duration,
}

impl Limits {
    /// From the computer's RAM in MiB: shed at 9% free (1.5-4 GiB), critical at 2.5% (512 MiB-1 GiB), back up at shed
    /// plus 1 GiB.
    pub fn for_total(total_mib: f64) -> Self {
        let shed = (total_mib * 0.09).clamp(1536.0, 4096.0);
        let critical = (total_mib * 0.025).clamp(512.0, 1024.0);
        Limits { shed_mib: shed, critical_mib: critical, recover_mib: shed + 1024.0, shed_gap: Duration::from_secs(5), critical_gap: Duration::from_secs(1), recover_hold: Duration::from_secs(60) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rung {
    Background,
    PromptCache,
    Trim,
    Mask,
    Reader,
    Guesser,
    Context,
    Pause,
}

pub const RUNGS: [Rung; 8] = [Rung::Background, Rung::PromptCache, Rung::Trim, Rung::Mask, Rung::Reader, Rung::Guesser, Rung::Context, Rung::Pause];

impl Rung {
    pub fn name(self) -> &'static str {
        match self {
            Rung::Background => "background",
            Rung::PromptCache => "prompt cache",
            Rung::Trim => "trim",
            Rung::Mask => "mask",
            Rung::Reader => "picture reader",
            Rung::Guesser => "guesser",
            Rung::Context => "context",
            Rung::Pause => "pause",
        }
    }
}

/// What the conductor does next.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// The app pauses (or resumes) its own background work.
    PauseBackground(bool),
    /// A POST /context body for the engine.
    Engine { rung: Rung, body: Value, undo: bool },
    /// New replies wait (true) or go again (false); the owner is told why.
    PauseReplies(bool),
}

/// What the brain loaded with, so the ladder only offers rungs that exist and knows where to climb back to.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub cache_mib: i64,
    pub ctx: u64,
    pub reader: bool,
    pub guesser: bool,
    pub mask_on: bool,
}

impl Loaded {
    /// From the engine's command line and environment as Lightsmith started it.
    pub fn from_args(args: &[String], env_mask: bool) -> Self {
        let after = |k: &[&str]| args.iter().position(|a| k.contains(&a.as_str())).and_then(|i| args.get(i + 1)).cloned();
        let cache_mib = after(&["--cache-ram", "-cram"]).and_then(|v| v.parse::<i64>().ok()).map(|v| if v < 0 { CACHE_DEFAULT_MIB } else { v }).unwrap_or(CACHE_DEFAULT_MIB);
        let ctx = after(&["-c", "--ctx-size"]).and_then(|v| v.parse().ok()).unwrap_or(0);
        Loaded {
            cache_mib,
            ctx,
            reader: after(&["--mmproj", "-mm"]).is_some(),
            guesser: after(&["-md", "--model-draft"]).is_some(),
            mask_on: env_mask,
        }
    }
}

/// The ladder's state: which rungs are given, and when it last moved.
#[derive(Debug, Clone)]
pub struct Ladder {
    pub limits: Limits,
    pub loaded: Loaded,
    /// The prompt cache's size now (MiB).
    pub cache_mib: i64,
    /// Rungs given, in the order they were given (the prompt cache once, however far it went down).
    pub given: Vec<Rung>,
    /// Rungs the engine refused (an older build): never asked again for this brain.
    pub refused: Vec<Rung>,
    /// The chat's length in tokens, from the app; 0 = unknown, so the context rung is skipped.
    pub chat_tokens: u64,
    pub ctx_now: u64,
    last_move: Option<Instant>,
    roomy_since: Option<Instant>,
    trimmed_at: Option<Instant>,
}

impl Ladder {
    pub fn new(limits: Limits, loaded: Loaded) -> Self {
        Ladder { limits, cache_mib: loaded.cache_mib, ctx_now: loaded.ctx, loaded, given: Vec::new(), refused: Vec::new(), chat_tokens: 0, last_move: None, roomy_since: None, trimmed_at: None }
    }

    fn has(&self, r: Rung) -> bool {
        self.given.contains(&r)
    }

    /// The next rung down, or None when nothing is left but waiting.
    fn next_down(&self) -> Option<Action> {
        for r in RUNGS {
            if self.refused.contains(&r) {
                continue;
            }
            let a = match r {
                Rung::Background if !self.has(r) => Some(Action::PauseBackground(true)),
                Rung::PromptCache if self.cache_mib > 0 => {
                    let to = (self.cache_mib - CACHE_STEP_MIB).max(0);
                    Some(Action::Engine { rung: r, body: json!({ "cache_ram_mib": to }), undo: false })
                }
                // trim is never undone (the pages come back by themselves when touched): once per low spell
                Rung::Trim if self.trimmed_at.is_none() => {
                    Some(Action::Engine { rung: r, body: json!({ "trim_ram": "experts" }), undo: false })
                }
                Rung::Mask if !self.loaded.mask_on && !self.has(r) => Some(Action::Engine { rung: r, body: json!({ "engine_keys": { "LLAMA_KQ_MASK_BUILD": "1" } }), undo: false }),
                Rung::Reader if self.loaded.reader && !self.has(r) => Some(Action::Engine { rung: r, body: json!({ "picture_reader": false }), undo: false }),
                Rung::Guesser if self.loaded.guesser && !self.has(r) => Some(Action::Engine { rung: r, body: json!({ "guesser": false }), undo: false }),
                Rung::Context if !self.has(r) && self.chat_tokens > 0 => {
                    let want = fit_ctx(self.chat_tokens);
                    (want < self.ctx_now).then(|| Action::Engine { rung: r, body: json!({ "n_ctx": want }), undo: false })
                }
                Rung::Pause if !self.has(r) => Some(Action::PauseReplies(true)),
                _ => None,
            };
            if a.is_some() {
                return a;
            }
        }
        None
    }

    /// The last rung given, taken back. The mask and trim stay (lossless and cheaper as they are).
    fn next_up(&self) -> Option<Action> {
        if self.has(Rung::Pause) {
            return Some(Action::PauseReplies(false));
        }
        for r in self.given.iter().rev() {
            let a = match r {
                Rung::Context => Some(Action::Engine { rung: *r, body: json!({ "n_ctx": self.loaded.ctx }), undo: true }),
                Rung::Guesser => Some(Action::Engine { rung: *r, body: json!({ "guesser": true }), undo: true }),
                Rung::Reader => Some(Action::Engine { rung: *r, body: json!({ "picture_reader": true }), undo: true }),
                Rung::PromptCache if self.cache_mib < self.loaded.cache_mib => {
                    let to = (self.cache_mib + CACHE_STEP_MIB).min(self.loaded.cache_mib);
                    Some(Action::Engine { rung: *r, body: json!({ "cache_ram_mib": to }), undo: true })
                }
                Rung::Background => Some(Action::PauseBackground(false)),
                _ => None,
            };
            if a.is_some() {
                return a;
            }
        }
        None
    }

    /// One look at free RAM (MiB). Returns what to do now, if anything.
    pub fn tick(&mut self, now: Instant, free_mib: f64) -> Option<Action> {
        let l = self.limits;
        let since = self.last_move.map(|t| now.duration_since(t));
        if free_mib < l.shed_mib {
            self.roomy_since = None;
            let gap = if free_mib < l.critical_mib { l.critical_gap } else { l.shed_gap };
            if since.is_some_and(|s| s < gap) {
                return None;
            }
            return self.next_down();
        }
        if free_mib >= l.recover_mib {
            let roomy = *self.roomy_since.get_or_insert(now);
            if now.duration_since(roomy) >= l.recover_hold && since.is_none_or(|s| s >= l.recover_hold) {
                let a = self.next_up();
                if a.is_some() {
                    self.roomy_since = Some(now); // one rung, then a full hold again
                }
                return a;
            }
            return None;
        }
        self.roomy_since = None; // in between: hold where it is
        None
    }

    /// The action was done (`ok`) or refused by the engine. `answer` is the engine's answer, for the prompt cache's size.
    pub fn done(&mut self, now: Instant, a: &Action, ok: bool) {
        self.last_move = Some(now);
        let (rung, undo) = match a {
            Action::PauseBackground(on) => (Rung::Background, !on),
            Action::PauseReplies(on) => (Rung::Pause, !on),
            Action::Engine { rung, undo, .. } => (*rung, *undo),
        };
        if !ok {
            if !undo && !self.refused.contains(&rung) {
                self.refused.push(rung);
            }
            return;
        }
        match (a, rung) {
            (Action::Engine { body, .. }, Rung::PromptCache) => {
                self.cache_mib = body["cache_ram_mib"].as_i64().unwrap_or(self.cache_mib);
                let full = self.cache_mib >= self.loaded.cache_mib;
                if full {
                    self.given.retain(|r| *r != rung);
                    if self.given.is_empty() {
                        self.trimmed_at = None;
                    }
                } else if !self.has(rung) {
                    self.given.push(rung);
                }
                return;
            }
            (Action::Engine { body, .. }, Rung::Context) => self.ctx_now = body["n_ctx"].as_u64().unwrap_or(self.ctx_now),
            (_, Rung::Trim) => {
                self.trimmed_at = Some(now);
                return; // never "given": nothing to take back
            }
            _ => {}
        }
        if undo {
            self.given.retain(|r| *r != rung);
            if self.given.is_empty() {
                self.trimmed_at = None; // all back: the next low spell may trim again
            }
        } else if !self.has(rung) {
            self.given.push(rung);
        }
    }
}

/// The context for a chat of `tokens`: the chat plus room for the answer, in whole 256s, never under CTX_MIN.
pub fn fit_ctx(tokens: u64) -> u64 {
    (tokens + CTX_ROOM).div_ceil(256).max(CTX_MIN.div_ceil(256)) * 256
}

/// One line for the conductor's log (data/conductor/memory-ladder.jsonl).
pub fn log_line(at_ms: u128, free_before: f64, a: &Action, ok: bool, answer: &Value, free_after: f64) -> Value {
    let (rung, body, undo) = match a {
        Action::PauseBackground(on) => (Rung::Background, json!({ "pause": on }), !on),
        Action::PauseReplies(on) => (Rung::Pause, json!({ "pause": on }), !on),
        Action::Engine { rung, body, undo } => (*rung, body.clone(), *undo),
    };
    // what the engine says it gave back, where it says (0278 prompt_cache, 0201 trim_ram)
    let freed = answer["prompt_cache"]["freed_mib"].as_f64().or_else(|| answer["trim_ram"]["freed_mib"].as_f64());
    json!({
        "at": at_ms as u64, "rung": rung.name(), "undo": undo, "ok": ok, "body": body,
        "free_ram_mib_before": free_before.round(), "free_ram_mib_after": free_after.round(),
        "freed_mib": freed.map(|f| f.round()), "answer": answer,
    })
}

/// The owner's line when replies wait (the bottom rung), in Lightsmith's professional voice.
pub fn pause_line(free_mib: f64) -> String {
    format!("Memory is low ({:.1} GB free) and the brain has given back all it can without stopping. New replies are paused until memory frees up. Closing other programs that use a lot of memory will let them continue.", free_mib / 1024.0)
}

/// POST /context on the engine: (ok, answer). A refusal (old engine, unknown key) is not ok. Rungs that remake the
/// context wait in the engine until no reply is running, so the read limit is long.
pub fn post_context(port: u16, body: &Value) -> (bool, Value) {
    let Ok(mut s) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)) else { return (false, Value::Null) };
    let _ = s.set_read_timeout(Some(Duration::from_secs(300)));
    let text = body.to_string();
    let req = format!("POST /context HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
    if s.write_all(req.as_bytes()).is_err() {
        return (false, Value::Null);
    }
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    let got = String::from_utf8_lossy(&got);
    let status: u16 = got.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let answer = got.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
    ((200..300).contains(&status), answer)
}

/// Free RAM in MiB now, or None where it can't be read.
pub fn free_mib() -> Option<f64> {
    crate::config::free_ram_now().map(|b| b as f64 / MIB)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded() -> Loaded {
        Loaded { cache_mib: 3072, ctx: 32768, reader: true, guesser: true, mask_on: false }
    }
    fn body_of(a: &Option<Action>) -> Value {
        match a {
            Some(Action::Engine { body, .. }) => body.clone(),
            _ => Value::Null,
        }
    }

    #[test]
    fn limits_follow_the_computer() {
        let l = Limits::for_total(32768.0);
        assert!((l.shed_mib - 2949.12).abs() < 0.1 && (l.critical_mib - 819.2).abs() < 0.1 && (l.recover_mib - 3973.12).abs() < 0.1);
        let small = Limits::for_total(8192.0);
        assert_eq!((small.shed_mib, small.critical_mib), (1536.0, 512.0));
    }

    #[test]
    fn reads_what_the_brain_loaded_with() {
        let a: Vec<String> = "-m x.gguf -c 32768 --cache-ram 4096 --mmproj r.gguf".split(' ').map(String::from).collect();
        assert_eq!(Loaded::from_args(&a, false), Loaded { cache_mib: 4096, ctx: 32768, reader: true, guesser: false, mask_on: false });
        let b: Vec<String> = "-m x.gguf -md d.gguf".split(' ').map(String::from).collect();
        let l = Loaded::from_args(&b, true);
        assert_eq!((l.cache_mib, l.guesser, l.mask_on), (CACHE_DEFAULT_MIB, true, true));
    }

    #[test]
    fn sheds_in_order_and_never_kills() {
        let mut d = Ladder::new(Limits::for_total(32768.0), loaded());
        d.chat_tokens = 9000;
        let t0 = Instant::now();
        let mut seen = Vec::new();
        for i in 0..40 {
            let now = t0 + Duration::from_secs(i * 6);
            if let Some(a) = d.tick(now, 2000.0) {
                d.done(now, &a, true);
                seen.push(a);
            }
        }
        assert_eq!(seen[0], Action::PauseBackground(true));
        assert_eq!(body_of(&Some(seen[1].clone())), json!({ "cache_ram_mib": 2048 }));
        assert_eq!(body_of(&Some(seen[2].clone())), json!({ "cache_ram_mib": 1024 }));
        assert_eq!(body_of(&Some(seen[3].clone())), json!({ "cache_ram_mib": 0 }));
        assert_eq!(body_of(&Some(seen[4].clone())), json!({ "trim_ram": "experts" }));
        assert_eq!(body_of(&Some(seen[5].clone())), json!({ "engine_keys": { "LLAMA_KQ_MASK_BUILD": "1" } }));
        assert_eq!(body_of(&Some(seen[6].clone())), json!({ "picture_reader": false }));
        assert_eq!(body_of(&Some(seen[7].clone())), json!({ "guesser": false }));
        assert_eq!(body_of(&Some(seen[8].clone())), json!({ "n_ctx": 13312 }));
        assert_eq!(seen[9], Action::PauseReplies(true));
        assert_eq!(seen.len(), 10, "nothing after the pause: no stop, no restart");
    }

    #[test]
    fn waits_between_rungs_faster_when_critical() {
        let mut d = Ladder::new(Limits::for_total(32768.0), loaded());
        let t0 = Instant::now();
        let a = d.tick(t0, 2000.0).unwrap();
        d.done(t0, &a, true);
        assert!(d.tick(t0 + Duration::from_secs(2), 2000.0).is_none(), "shed: one rung per 5 s");
        assert!(d.tick(t0 + Duration::from_secs(2), 600.0).is_some(), "critical: one rung a second");
        assert!(d.tick(t0 + Duration::from_secs(9), 3500.0).is_none(), "between shed and recover: hold");
    }

    #[test]
    fn a_refused_rung_is_skipped() {
        let mut d = Ladder::new(Limits::for_total(32768.0), loaded());
        let t0 = Instant::now();
        let a = d.tick(t0, 2000.0).unwrap();
        d.done(t0, &a, true);
        let t1 = t0 + Duration::from_secs(6);
        let a = d.tick(t1, 2000.0).unwrap();
        assert_eq!(body_of(&Some(a.clone())), json!({ "cache_ram_mib": 2048 }));
        d.done(t1, &a, false); // an engine without 0278
        let t2 = t1 + Duration::from_secs(6);
        assert_eq!(body_of(&d.tick(t2, 2000.0)), json!({ "trim_ram": "experts" }));
    }

    #[test]
    fn climbs_back_one_rung_a_minute_in_reverse() {
        let mut d = Ladder::new(Limits::for_total(32768.0), Loaded { cache_mib: 2048, ctx: 32768, reader: true, guesser: false, mask_on: true });
        let mut now = Instant::now();
        for _ in 0..12 {
            now += Duration::from_secs(6);
            if let Some(a) = d.tick(now, 2000.0) {
                d.done(now, &a, true);
            }
        }
        assert!(d.given.contains(&Rung::Pause));
        let mut up = Vec::new();
        for _ in 0..60 {
            now += Duration::from_secs(10);
            if let Some(a) = d.tick(now, 9000.0) {
                d.done(now, &a, true);
                up.push(a);
            }
        }
        assert_eq!(up[0], Action::PauseReplies(false));
        assert_eq!(body_of(&Some(up[1].clone())), json!({ "picture_reader": true }));
        assert_eq!(body_of(&Some(up[2].clone())), json!({ "cache_ram_mib": 1024 }));
        assert_eq!(body_of(&Some(up[3].clone())), json!({ "cache_ram_mib": 2048 }));
        assert_eq!(up[4], Action::PauseBackground(false));
        assert_eq!(up.len(), 5);
        assert!(d.given.is_empty());
    }

    #[test]
    fn context_fits_the_chat() {
        assert_eq!(fit_ctx(100), 8192);
        assert_eq!(fit_ctx(9000), 13312);
        let mut d = Ladder::new(Limits::for_total(32768.0), Loaded { cache_mib: 0, ctx: 8192, reader: false, guesser: false, mask_on: true });
        d.chat_tokens = 9000;
        d.given.push(Rung::Background);
        d.trimmed_at = Some(Instant::now());
        assert_eq!(d.tick(Instant::now(), 2000.0), Some(Action::PauseReplies(true)), "never a bigger context, and no rung it lacks");
    }

    #[test]
    fn the_log_says_what_each_rung_gave() {
        let a = Action::Engine { rung: Rung::PromptCache, body: json!({ "cache_ram_mib": 0 }), undo: false };
        let l = log_line(1, 700.0, &a, true, &json!({ "prompt_cache": { "freed_mib": 2360.9 } }), 3061.0);
        assert_eq!((l["rung"].as_str(), l["freed_mib"].as_f64(), l["free_ram_mib_after"].as_f64()), (Some("prompt cache"), Some(2361.0), Some(3061.0)));
        assert!(pause_line(700.0).contains("0.7 GB free"));
    }
}
