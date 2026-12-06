//! The wake word (Settings, Voice, Wake word; off unless turned on): while the window is open (in the tray too), the
//! microphone listens for "Hey Lightsmith" and sends what follows as a message. Bob's "Hey Bob" listener
//! (public/voice.js) with the same rules: speech is anything louder than 0.015 RMS; a stretch of it ends after 0.8 s
//! of quiet or 12 s in all, and counts only with more than 0.35 s of speech in it. Each stretch is transcribed by the
//! brain (/api/transcribe, the local Whisper) and kept only when it starts with the wake word; the wake word on its
//! own waits up to 8 s for the request. Nothing is sent anywhere else, and nothing is kept.
use std::time::{Duration, Instant};

pub const RATE: usize = 16_000;
const STEP: usize = RATE / 10;
const LOUD: f32 = 0.015;
const QUIET_END: f32 = 0.8;
const LONGEST: f32 = 12.0;
const ENOUGH: f32 = 0.35;
/// Kept from just before speech starts, so the first word isn't clipped.
const BEFORE: usize = RATE * 3 / 10;
/// How long "Hey Lightsmith" on its own waits for the request.
pub const ARMED_FOR: Duration = Duration::from_secs(8);

fn rms(a: &[f32]) -> f32 { if a.is_empty() { 0.0 } else { (a.iter().map(|x| x * x).sum::<f32>() / a.len() as f32).sqrt() } }

/// Cuts a running 16 kHz stream into stretches of speech.
#[derive(Default)]
pub struct Listener {
    pending: Vec<f32>,
    before: Vec<f32>,
    parts: Vec<f32>,
    speaking: bool,
    silent_for: f32,
    heard_for: f32,
}

impl Listener {
    /// Takes the next samples; returns each stretch of speech that ended in them.
    pub fn feed(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut out = vec![];
        while self.pending.len() >= STEP {
            let chunk: Vec<f32> = self.pending.drain(..STEP).collect();
            let secs = STEP as f32 / RATE as f32;
            let loud = rms(&chunk) > LOUD;
            if loud && !self.speaking { self.speaking = true; self.parts = std::mem::take(&mut self.before); }
            if self.speaking {
                self.parts.extend_from_slice(&chunk);
                if loud { self.silent_for = 0.0; self.heard_for += secs; } else { self.silent_for += secs; }
                let total = self.parts.len() as f32 / RATE as f32;
                if self.silent_for > QUIET_END || total > LONGEST {
                    let audio = std::mem::take(&mut self.parts);
                    if self.heard_for > ENOUGH { out.push(audio); }
                    self.speaking = false; self.silent_for = 0.0; self.heard_for = 0.0;
                }
            } else {
                self.before.extend_from_slice(&chunk);
                let extra = self.before.len().saturating_sub(BEFORE);
                self.before.drain(..extra);
            }
        }
        out
    }

    /// Forgets a stretch in progress (the microphone paused while the app reads aloud or you dictate).
    pub fn reset(&mut self) { *self = Listener::default(); }
}

/// Words, lower case, letters and digits only.
fn words(text: &str) -> Vec<(String, usize)> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut end = 0;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '\'' { cur.extend(c.to_lowercase()); end = i + c.len_utf8(); }
        else if !cur.is_empty() { out.push((std::mem::take(&mut cur), end)); }
    }
    if !cur.is_empty() { out.push((cur, end)); }
    out
}

/// When `text` starts with the wake word ("Hey Lightsmith", "OK Lightsmith", "Lightsmith", and Whisper's
/// "Light Smith"), what follows it (maybe nothing); else None.
pub fn wake_word(text: &str) -> Option<String> {
    let w = words(text);
    let mut i = 0;
    if w.first().is_some_and(|(x, _)| matches!(x.as_str(), "hey" | "hi" | "ok" | "okay" | "yo")) { i = 1; }
    let end = match (w.get(i).map(|x| x.0.as_str()), w.get(i + 1).map(|x| x.0.as_str())) {
        (Some("lightsmith" | "lightsmiths"), _) => w[i].1,
        (Some("light"), Some("smith" | "smiths")) => w[i + 1].1,
        _ => return None,
    };
    Some(text[end..].trim_start_matches(|c: char| !c.is_alphanumeric()).trim().to_string())
}

/// What a transcribed stretch means: the request to send, if any, and whether to wait for one.
#[derive(Debug, PartialEq)]
pub enum Heard { Send(String), Arm, Nothing }

pub fn heard(text: &str, armed_until: Option<Instant>, now: Instant) -> Heard {
    let text = text.trim();
    if text.is_empty() { return Heard::Nothing; }
    if armed_until.is_some_and(|t| now < t) { return Heard::Send(wake_word(text).filter(|r| !r.is_empty()).unwrap_or_else(|| text.to_string())); }
    match wake_word(text) {
        Some(rest) if rest.is_empty() => Heard::Arm,
        Some(rest) => Heard::Send(rest),
        None => Heard::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amp: f32) -> Vec<f32> { (0..(secs * RATE as f32) as usize).map(|i| amp * ((i as f32) * 0.05).sin()).collect() }

    #[test]
    fn speech_followed_by_quiet_is_one_stretch_and_a_click_is_none() {
        let mut l = Listener::default();
        let mut s = tone(1.0, 0.0);
        s.extend(tone(1.2, 0.2));
        s.extend(tone(1.0, 0.0));
        let got = l.feed(&s);
        assert_eq!(got.len(), 1);
        let secs = got[0].len() as f32 / RATE as f32;
        assert!(secs > 1.4 && secs < 2.4, "speech, a little before it and the quiet that ended it: {}", secs);
        assert!(l.feed(&[tone(0.2, 0.3), tone(1.0, 0.0)].concat()).is_empty(), "0.2 s is too short to count");
        // Fed in small pieces, the same.
        let mut l = Listener::default();
        let n: usize = s.chunks(333).map(|c| l.feed(c).len()).sum();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_long_stretch_is_cut_at_twelve_seconds() {
        let mut l = Listener::default();
        assert_eq!(l.feed(&tone(13.0, 0.2)).len(), 1);
    }

    #[test]
    fn the_wake_word_starts_a_request() {
        assert_eq!(wake_word("Hey Lightsmith, what's the weather?").as_deref(), Some("what's the weather?"));
        assert_eq!(wake_word("hey light smith. Open my notes").as_deref(), Some("Open my notes"));
        assert_eq!(wake_word("Lightsmith").as_deref(), Some(""));
        assert_eq!(wake_word("OK, Lightsmith!").as_deref(), Some(""));
        assert_eq!(wake_word("The lightsmith is here"), None);
        assert_eq!(wake_word("Hey Bob, hello"), None);
        let now = Instant::now();
        assert_eq!(heard("Hey Lightsmith, set a timer", None, now), Heard::Send("set a timer".into()));
        assert_eq!(heard("Hey Lightsmith.", None, now), Heard::Arm);
        assert_eq!(heard("Set a timer for ten minutes", Some(now + ARMED_FOR), now), Heard::Send("Set a timer for ten minutes".into()));
        assert_eq!(heard("Set a timer", Some(now), now + Duration::from_secs(9)), Heard::Nothing, "the wait ran out");
        assert_eq!(heard("   ", None, now), Heard::Nothing);
    }
}
