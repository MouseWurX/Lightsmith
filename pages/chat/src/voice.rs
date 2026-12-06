// Voice for the chat page: playing Bob's spoken replies and push-to-talk recording, on the brain's voice API:
//
// - POST /api/speak returns a WAV (RIFF PCM, usually 16-bit mono at 22050 or 24000 Hz), played by `Player`
// - POST /api/transcribe takes a 16 kHz mono 16-bit WAV (at most 15 MB), made by `Recorder`
//
// Windows and macOS use the system's audio devices through cpal. Linux uses PipeWire's, PulseAudio's or ALSA's own
// command-line tools (pw-play, paplay, aplay; pw-record, parecord, arecord), so building needs no ALSA headers. Other
// systems (Android and the rest) answer that voice isn't available yet.
//
// Both are cheap to make: a device opens only on play or start. Nothing here panics; every device problem comes back
// as a short sentence for the page to show.
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The longest recording kept: five minutes of 16 kHz 16-bit mono is 9.6 MB, well under the brain's 15 MB limit.
pub const MAX_SECONDS: u32 = 300;
/// The rate /api/transcribe expects.
pub const TRANSCRIBE_RATE: u32 = 16_000;

// ---------- WAV files ----------

pub mod wav {
    /// Sound as mono samples from -1 to 1.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Pcm {
        pub rate: u32,
        pub samples: Vec<f32>,
    }

    fn u16le(b: &[u8], at: usize) -> u16 { u16::from_le_bytes([b[at], b[at + 1]]) }
    fn u32le(b: &[u8], at: usize) -> u32 { u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) }

    /// Reads a RIFF WAV: 8, 16, 24 or 32-bit integer or 32-bit float, any channel count (mixed down to mono), with its
    /// blocks in any order (LIST and others are skipped). A data block whose stated size runs past the end (as some
    /// streaming writers leave it) is read to the end.
    pub fn decode(bytes: &[u8]) -> Result<Pcm, String> {
        if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err("The sound isn't a WAV file.".into());
        }
        // (format, channels, rate, bits)
        let mut fmt: Option<(u16, u16, u32, u16)> = None;
        let mut at = 12usize;
        while at.saturating_add(8) <= bytes.len() {
            let id = &bytes[at..at + 4];
            let size = u32le(bytes, at + 4) as usize;
            let body = at + 8;
            let end = body.saturating_add(size).min(bytes.len());
            if id == b"fmt " {
                if end - body < 16 { return Err("The WAV file's format block is damaged.".into()); }
                let mut tag = u16le(bytes, body);
                // WAVE_FORMAT_EXTENSIBLE: the real format is the first two bytes of the sub-format GUID.
                if tag == 0xFFFE && end - body >= 26 { tag = u16le(bytes, body + 24); }
                fmt = Some((tag, u16le(bytes, body + 2), u32le(bytes, body + 4), u16le(bytes, body + 14)));
            } else if id == b"data" {
                let (tag, ch, rate, bits) = fmt.ok_or("The WAV file has no format block before its sound.")?;
                return convert(&bytes[body..end], tag, ch, rate, bits);
            }
            // Blocks are padded to an even length.
            at = body.saturating_add(size).saturating_add(size & 1);
        }
        Err("The WAV file has no sound in it.".into())
    }

    fn convert(data: &[u8], tag: u16, ch: u16, rate: u32, bits: u16) -> Result<Pcm, String> {
        if ch == 0 || rate == 0 { return Err("The WAV file's format block is damaged.".into()); }
        let width = match (tag, bits) {
            (1, 8) => 1,
            (1, 16) => 2,
            (1, 24) => 3,
            (1, 32) | (3, 32) => 4,
            _ => return Err(format!("This kind of WAV isn't supported yet (format {}, {}-bit).", tag, bits)),
        };
        let one = |s: &[u8]| -> f32 {
            match (tag, width) {
                (1, 1) => (s[0] as f32 - 128.0) / 128.0,
                (1, 2) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32_768.0,
                (1, 3) => (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0,
                (1, _) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
                _ => {
                    let v = f32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                    if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
                }
            }
        };
        // A part frame at the end (a cut-off download) is left out.
        let n = ch as f32;
        let samples = data.chunks_exact(width * ch as usize).map(|f| f.chunks_exact(width).map(one).sum::<f32>() / n).collect();
        Ok(Pcm { rate, samples })
    }

    /// A 16-bit mono WAV (44-byte header) of samples from -1 to 1; louder ones are clipped.
    pub fn encode16(rate: u32, mono: &[f32]) -> Vec<u8> {
        let data = (mono.len() * 2) as u32;
        let mut out = Vec::with_capacity(44 + mono.len() * 2);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes()); // bytes per second
        out.extend_from_slice(&2u16.to_le_bytes()); // bytes per frame
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        for s in mono {
            // NaN becomes 0 (`as` saturates and maps NaN to zero).
            out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes());
        }
        out
    }

    /// Changes the rate by straight-line steps between samples. The first and last samples are kept as they are.
    pub fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
        if from == to || from == 0 || to == 0 || samples.len() < 2 { return samples.to_vec(); }
        let n = samples.len();
        let m = ((n as u64 * to as u64 + from as u64 / 2) / from as u64).max(2) as usize;
        let step = (n - 1) as f64 / (m - 1) as f64;
        (0..m)
            .map(|j| {
                let p = j as f64 * step;
                let i = (p as usize).min(n - 1);
                let t = (p - i as f64) as f32;
                let (a, b) = (samples[i], samples[(i + 1).min(n - 1)]);
                a + (b - a) * t
            })
            .collect()
    }
}

// ---------- What a recording has so far ----------

/// Shared between the recorder and whatever feeds it (the device callback or the tool's reader thread).
struct Take {
    rate: u32,
    samples: Vec<f32>,
    cap: usize,
    peak: f32,
    at: Instant,
    /// The device or tool stopped on its own.
    ended: bool,
}

impl Take {
    fn new(rate: u32) -> Self {
        Take { rate, samples: Vec::new(), cap: rate as usize * MAX_SECONDS as usize, peak: 0.0, at: Instant::now(), ended: false }
    }

    /// Adds mono samples up to the cap (the rest are dropped) and moves the meter.
    #[cfg_attr(not(any(windows, target_os = "macos", all(unix, not(any(target_os = "ios", target_os = "android"))))), allow(dead_code))]
    fn push(&mut self, mono: impl Iterator<Item = f32>) {
        let room = self.cap.saturating_sub(self.samples.len());
        let mut loud = 0f32;
        for s in mono.take(room) {
            loud = loud.max(s.abs());
            self.samples.push(s);
        }
        self.peak = loud.min(1.0).max(fall(self.peak, self.at.elapsed().as_secs_f32()));
        self.at = Instant::now();
    }

    fn full(&self) -> bool { self.samples.len() >= self.cap }

    fn level(&self) -> f32 { fall(self.peak, self.at.elapsed().as_secs_f32()) }
}

/// A meter's peak, halving every 0.15 s, so it falls smoothly between bursts of sound.
fn fall(peak: f32, secs: f32) -> f32 { (peak * 0.5f32.powf(secs / 0.15)).clamp(0.0, 1.0) }

/// 16-bit little-endian bytes to samples. A byte left over (a read can end mid-sample) is kept in `carry` for the next.
#[cfg_attr(not(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))), allow(dead_code))]
fn s16le(carry: &mut Option<u8>, bytes: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(bytes.len() / 2 + 1);
    let mut rest = bytes;
    if let (Some(lo), Some((&hi, tail))) = (*carry, rest.split_first()) {
        out.push(i16::from_le_bytes([lo, hi]) as f32 / 32_768.0);
        *carry = None;
        rest = tail;
    }
    let mut pairs = rest.chunks_exact(2);
    out.extend(pairs.by_ref().map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32_768.0));
    if let [b] = pairs.remainder() { *carry = Some(*b); }
    out
}

// ---------- Player and Recorder ----------

/// Plays one WAV at a time on the default output device.
pub struct Player {
    sys: sys::Out,
}

impl Default for Player {
    fn default() -> Self { Self::new() }
}

impl Player {
    /// Opens nothing yet.
    pub fn new() -> Self { Player { sys: sys::Out::new() } }

    /// Stops whatever is playing and plays this WAV. Returns once it has started (on Linux, after up to 0.15 s spent
    /// checking that the player tool found a sound server).
    pub fn play(&mut self, wav: &[u8]) -> Result<(), String> {
        let pcm = wav::decode(wav)?;
        self.sys.stop();
        self.sys.play(pcm)
    }

    pub fn stop(&mut self) { self.sys.stop(); }

    /// True from play until the sound ends or is stopped.
    pub fn playing(&self) -> bool { self.sys.playing() }
}

/// Push-to-talk from the default input device, giving a 16 kHz mono 16-bit WAV for /api/transcribe.
pub struct Recorder {
    take: Arc<Mutex<Take>>,
    sys: sys::In,
    on: bool,
}

impl Default for Recorder {
    fn default() -> Self { Self::new() }
}

impl Recorder {
    /// Opens nothing yet.
    pub fn new() -> Self { Recorder { take: Arc::new(Mutex::new(Take::new(TRANSCRIBE_RATE))), sys: sys::In::new(), on: false } }

    /// Starts recording (a recording already going on carries on).
    pub fn start(&mut self) -> Result<(), String> {
        if self.on { return Ok(()); }
        self.sys.start(&self.take)?;
        self.on = true;
        Ok(())
    }

    /// Stops and returns the recording as a 16 kHz mono 16-bit WAV.
    pub fn stop(&mut self) -> Result<Vec<u8>, String> {
        if !self.on { return Err("Nothing is being recorded.".into()); }
        self.on = false;
        self.sys.stop();
        let (rate, samples) = match self.take.lock() {
            Ok(mut t) => (t.rate, std::mem::take(&mut t.samples)),
            Err(_) => return Err("The recording was lost.".into()),
        };
        if samples.is_empty() {
            return Err("The microphone recorded nothing. Check that it's connected and that Lightsmith may use it.".into());
        }
        Ok(wav::encode16(TRANSCRIBE_RATE, &wav::resample(&samples, rate, TRANSCRIBE_RATE)))
    }

    /// True from start until stop, or until the five-minute cap is reached or the device stops on its own. Once it
    /// turns false, call `stop` to get what was recorded (or the reason there's nothing).
    pub fn recording(&self) -> bool {
        self.on && self.take.lock().map(|t| !t.full() && !t.ended).unwrap_or(false)
    }

    /// What was recorded since the last call, as 16 kHz mono, while recording goes on (the wake word's listener).
    pub fn take_samples(&mut self) -> Vec<f32> {
        if !self.on { return vec![]; }
        let (rate, samples) = match self.take.lock() { Ok(mut t) => (t.rate, std::mem::take(&mut t.samples)), Err(_) => return vec![] };
        wav::resample(&samples, rate, TRANSCRIBE_RATE)
    }

    /// The recent peak, 0 to 1, for a meter.
    pub fn level(&self) -> f32 {
        if !self.on { return 0.0; }
        self.take.lock().map(|t| t.level()).unwrap_or(0.0)
    }
}

// ---------- Linux and similar: the sound server's own tools ----------

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod sys {
    use super::{s16le, wav, Take, TRANSCRIBE_RATE};
    use std::io::{Read, Write};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    // Each reads a WAV on its standard input (paplay does when given no file).
    const PLAYERS: &[&[&str]] = &[&["pw-play", "-"], &["paplay"], &["aplay", "-q", "-"]];
    // Each writes raw 16 kHz mono s16le on its standard output.
    const RECORDERS: &[&[&str]] = &[
        &["pw-record", "--rate", "16000", "--channels", "1", "--format", "s16", "-"],
        &["parecord", "--raw", "--rate=16000", "--channels=1", "--format=s16le"],
        &["arecord", "-q", "-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "raw"],
    ];

    /// A tool that finds no sound server quits at once; this waits up to 0.15 s to see whether it did.
    fn quits_at_once(child: &mut Child) -> Option<ExitStatus> {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(150) {
            if let Ok(Some(st)) = child.try_wait() { return Some(st); }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }

    fn end(child: &mut Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    pub struct Out {
        child: Mutex<Option<Child>>,
    }

    impl Out {
        pub fn new() -> Self { Out { child: Mutex::new(None) } }

        pub fn play(&mut self, pcm: wav::Pcm) -> Result<(), String> {
            // Written again as plain 16-bit mono, which every one of the tools reads, whatever the brain sent.
            let bytes = Arc::new(wav::encode16(pcm.rate, &pcm.samples));
            let mut found = false;
            for cmd in PLAYERS {
                let Ok(mut child) = Command::new(cmd[0]).args(&cmd[1..]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
                else { continue };
                found = true;
                // The tool reads as it plays, so the writing happens on its own thread; it ends when the tool does.
                if let Some(mut stdin) = child.stdin.take() {
                    let b = bytes.clone();
                    std::thread::spawn(move || { let _ = stdin.write_all(&b); });
                }
                match quits_at_once(&mut child) {
                    Some(st) if !st.success() => continue,
                    _ => {}
                }
                if let Ok(mut c) = self.child.lock() { *c = Some(child); }
                return Ok(());
            }
            Err(if found { "The speaker couldn't start: no sound server answered." } else { "No audio player found. Install PipeWire, PulseAudio or ALSA utilities." }.into())
        }

        pub fn stop(&mut self) {
            if let Ok(mut c) = self.child.lock() { if let Some(mut child) = c.take() { end(&mut child); } }
        }

        pub fn playing(&self) -> bool {
            self.child.lock().map(|mut c| c.as_mut().is_some_and(|ch| matches!(ch.try_wait(), Ok(None)))).unwrap_or(false)
        }
    }

    impl Drop for Out {
        fn drop(&mut self) { self.stop(); }
    }

    pub struct In {
        child: Option<Child>,
        reader: Option<JoinHandle<()>>,
    }

    impl In {
        pub fn new() -> Self { In { child: None, reader: None } }

        pub fn start(&mut self, take: &Arc<Mutex<Take>>) -> Result<(), String> {
            let mut found = false;
            for cmd in RECORDERS {
                let Ok(mut child) = Command::new(cmd[0]).args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
                else { continue };
                found = true;
                if let Ok(mut t) = take.lock() { *t = Take::new(TRANSCRIBE_RATE); }
                let Some(mut out) = child.stdout.take() else { end(&mut child); continue };
                let feed = take.clone();
                let reader = std::thread::spawn(move || {
                    let (mut buf, mut carry) = ([0u8; 4096], None);
                    loop {
                        match out.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let s = s16le(&mut carry, &buf[..n]);
                                if let Ok(mut t) = feed.lock() { t.push(s.into_iter()); }
                            }
                        }
                    }
                    if let Ok(mut t) = feed.lock() { t.ended = true; }
                });
                // A recorder that ends at once didn't reach a microphone, whatever its exit status.
                if quits_at_once(&mut child).is_some() {
                    let _ = reader.join();
                    continue;
                }
                self.child = Some(child);
                self.reader = Some(reader);
                return Ok(());
            }
            Err(if found { "The microphone couldn't start: no sound server answered." } else { "No audio recorder found. Install PipeWire, PulseAudio or ALSA utilities." }.into())
        }

        pub fn stop(&mut self) {
            if let Some(mut child) = self.child.take() { end(&mut child); }
            // The reader ends once the tool's output closes, which killing it does.
            if let Some(r) = self.reader.take() { let _ = r.join(); }
        }
    }

    impl Drop for In {
        fn drop(&mut self) { self.stop(); }
    }
}

// ---------- Windows and macOS: cpal ----------

#[cfg(any(windows, target_os = "macos"))]
mod sys {
    use super::{wav, Take};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    /// Errors a stream carries on through (a glitch, a route change); every other one ends it.
    fn fatal(e: &cpal::Error) -> bool { !matches!(e.kind(), ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied) }

    pub struct Out {
        stream: Option<Stream>,
        done: Arc<AtomicBool>,
    }

    impl Out {
        pub fn new() -> Self { Out { stream: None, done: Arc::new(AtomicBool::new(true)) } }

        pub fn play(&mut self, pcm: wav::Pcm) -> Result<(), String> {
            let speaker = |e: cpal::Error| format!("The speaker couldn't start: {}", e);
            let device = cpal::default_host().default_output_device().ok_or("No speaker found.")?;
            let sup = device.default_output_config().map_err(speaker)?;
            let cfg = sup.config();
            let samples = Arc::new(wav::resample(&pcm.samples, pcm.rate, cfg.sample_rate));
            let done = Arc::new(AtomicBool::new(false));
            let (s, d) = (samples, done.clone());
            let stream = match sup.sample_format() {
                SampleFormat::F32 => out::<f32>(&device, cfg, s, d),
                SampleFormat::F64 => out::<f64>(&device, cfg, s, d),
                SampleFormat::I16 => out::<i16>(&device, cfg, s, d),
                SampleFormat::I32 => out::<i32>(&device, cfg, s, d),
                SampleFormat::I8 => out::<i8>(&device, cfg, s, d),
                SampleFormat::U16 => out::<u16>(&device, cfg, s, d),
                SampleFormat::U32 => out::<u32>(&device, cfg, s, d),
                SampleFormat::U8 => out::<u8>(&device, cfg, s, d),
                f => return Err(format!("The speaker couldn't start: its sample format ({}) isn't supported yet.", f)),
            }
            .map_err(speaker)?;
            stream.play().map_err(speaker)?;
            self.stream = Some(stream);
            self.done = done;
            Ok(())
        }

        pub fn stop(&mut self) {
            self.stream = None;
            self.done.store(true, Ordering::Relaxed);
        }

        pub fn playing(&self) -> bool { self.stream.is_some() && !self.done.load(Ordering::Relaxed) }
    }

    /// An output stream that plays the mono samples on every channel, then silence once they run out.
    fn out<T: SizedSample + FromSample<f32>>(device: &cpal::Device, cfg: StreamConfig, samples: Arc<Vec<f32>>, done: Arc<AtomicBool>) -> Result<Stream, cpal::Error> {
        let ch = (cfg.channels as usize).max(1);
        let failed = done.clone();
        let mut pos = 0usize;
        device.build_output_stream::<T, _, _>(
            cfg,
            move |buf: &mut [T], _| {
                for frame in buf.chunks_mut(ch) {
                    let s = match samples.get(pos) {
                        Some(s) => { pos += 1; *s }
                        None => { done.store(true, Ordering::Relaxed); 0.0 }
                    };
                    for x in frame { *x = s.to_sample::<T>(); }
                }
            },
            move |e| if fatal(&e) { failed.store(true, Ordering::Relaxed) },
            None,
        )
    }

    pub struct In {
        stream: Option<Stream>,
    }

    impl In {
        pub fn new() -> Self { In { stream: None } }

        pub fn start(&mut self, take: &Arc<Mutex<Take>>) -> Result<(), String> {
            let mic = |e: cpal::Error| format!("The microphone couldn't start: {}", e);
            let device = cpal::default_host().default_input_device().ok_or("No microphone found.")?;
            let sup = device.default_input_config().map_err(mic)?;
            let cfg = sup.config();
            if let Ok(mut t) = take.lock() { *t = Take::new(cfg.sample_rate); }
            let t = take.clone();
            let stream = match sup.sample_format() {
                SampleFormat::F32 => inp::<f32>(&device, cfg, t),
                SampleFormat::F64 => inp::<f64>(&device, cfg, t),
                SampleFormat::I16 => inp::<i16>(&device, cfg, t),
                SampleFormat::I32 => inp::<i32>(&device, cfg, t),
                SampleFormat::I8 => inp::<i8>(&device, cfg, t),
                SampleFormat::U16 => inp::<u16>(&device, cfg, t),
                SampleFormat::U32 => inp::<u32>(&device, cfg, t),
                SampleFormat::U8 => inp::<u8>(&device, cfg, t),
                f => return Err(format!("The microphone couldn't start: its sample format ({}) isn't supported yet.", f)),
            }
            .map_err(mic)?;
            stream.play().map_err(mic)?;
            self.stream = Some(stream);
            Ok(())
        }

        pub fn stop(&mut self) { self.stream = None; }
    }

    /// An input stream that mixes each frame down to mono and adds it to the take.
    fn inp<T: SizedSample>(device: &cpal::Device, cfg: StreamConfig, take: Arc<Mutex<Take>>) -> Result<Stream, cpal::Error>
    where
        f32: FromSample<T>,
    {
        let ch = (cfg.channels as usize).max(1);
        let failed = take.clone();
        device.build_input_stream::<T, _, _>(
            cfg,
            move |buf: &[T], _| {
                if let Ok(mut t) = take.lock() {
                    t.push(buf.chunks(ch).map(|f| f.iter().map(|x| x.to_sample::<f32>()).sum::<f32>() / f.len() as f32));
                }
            },
            move |e| if fatal(&e) { if let Ok(mut t) = failed.lock() { t.ended = true; } },
            None,
        )
    }
}

// ---------- Everything else (Android and the rest) ----------

#[cfg(not(any(windows, target_os = "macos", all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))))]
mod sys {
    use super::{wav, Take};
    use std::sync::{Arc, Mutex};

    const UNAVAILABLE: &str = "Voice isn't available on this system yet.";

    pub struct Out;
    impl Out {
        pub fn new() -> Self { Out }
        pub fn play(&mut self, _pcm: wav::Pcm) -> Result<(), String> { Err(UNAVAILABLE.into()) }
        pub fn stop(&mut self) {}
        pub fn playing(&self) -> bool { false }
    }

    pub struct In;
    impl In {
        pub fn new() -> Self { In }
        pub fn start(&mut self, _take: &Arc<Mutex<Take>>) -> Result<(), String> { Err(UNAVAILABLE.into()) }
        pub fn stop(&mut self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::wav::{decode, encode16, resample};
    use super::*;

    /// A WAV with the given format block and data, and any extra blocks before the data.
    fn make(tag: u16, ch: u16, rate: u32, bits: u16, extra: &[u8], data: &[u8]) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&tag.to_le_bytes());
        f.extend_from_slice(&ch.to_le_bytes());
        f.extend_from_slice(&rate.to_le_bytes());
        let align = ch * bits / 8;
        f.extend_from_slice(&(rate * align as u32).to_le_bytes());
        f.extend_from_slice(&align.to_le_bytes());
        f.extend_from_slice(&bits.to_le_bytes());
        let mut body = b"WAVE".to_vec();
        body.extend_from_slice(b"fmt ");
        body.extend_from_slice(&(f.len() as u32).to_le_bytes());
        body.extend_from_slice(&f);
        body.extend_from_slice(extra);
        body.extend_from_slice(b"data");
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn i16s(v: &[i16]) -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() }
    fn close(a: f32, b: f32) -> bool { (a - b).abs() < 1e-3 }

    #[test]
    fn sixteen_bit_mono() {
        let p = decode(&make(1, 1, 24_000, 16, &[], &i16s(&[0, 16_384, -32_768, 32_767]))).unwrap();
        assert_eq!(p.rate, 24_000);
        assert_eq!(p.samples.len(), 4);
        assert!(close(p.samples[1], 0.5) && close(p.samples[2], -1.0) && close(p.samples[3], 1.0));
    }

    #[test]
    fn stereo_is_mixed_down() {
        let p = decode(&make(1, 2, 22_050, 16, &[], &i16s(&[16_384, 0, -16_384, -16_384]))).unwrap();
        assert_eq!(p.samples.len(), 2);
        assert!(close(p.samples[0], 0.25) && close(p.samples[1], -0.5));
    }

    #[test]
    fn float_and_eight_bit_and_32_bit() {
        let f: Vec<u8> = [0.5f32, -0.25, f32::NAN, 3.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        let p = decode(&make(3, 1, 16_000, 32, &[], &f)).unwrap();
        assert_eq!(p.samples, vec![0.5, -0.25, 0.0, 1.0]);

        let p = decode(&make(1, 1, 8_000, 8, &[], &[128, 255, 0])).unwrap();
        assert!(close(p.samples[0], 0.0) && close(p.samples[1], 127.0 / 128.0) && close(p.samples[2], -1.0));

        let w: Vec<u8> = [i32::MIN, 1 << 30].iter().flat_map(|x| x.to_le_bytes()).collect();
        let p = decode(&make(1, 1, 8_000, 32, &[], &w)).unwrap();
        assert!(close(p.samples[0], -1.0) && close(p.samples[1], 0.5));
    }

    #[test]
    fn extensible_format() {
        // A 40-byte format block whose sub-format GUID starts with 1 (PCM).
        let mut w = make(0xFFFE, 1, 16_000, 16, &[], &i16s(&[16_384]));
        let fmt_end = 12 + 8 + 16;
        // cbSize, valid bits, channel mask, then KSDATAFORMAT_SUBTYPE_PCM.
        let mut ext = vec![22u8, 0, 16, 0, 4, 0, 0, 0];
        ext.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
        w.splice(fmt_end..fmt_end, ext);
        w[16..20].copy_from_slice(&40u32.to_le_bytes());
        let riff = (w.len() - 8) as u32;
        w[4..8].copy_from_slice(&riff.to_le_bytes());
        assert!(close(decode(&w).unwrap().samples[0], 0.5));
    }

    #[test]
    fn blocks_before_data_are_skipped() {
        // An odd-sized LIST block (padded to even) before the data.
        let mut list = b"LIST".to_vec();
        list.extend_from_slice(&5u32.to_le_bytes());
        list.extend_from_slice(b"INFOa\0");
        let p = decode(&make(1, 1, 24_000, 16, &list, &i16s(&[16_384, -16_384]))).unwrap();
        assert_eq!(p.samples.len(), 2);
        assert!(close(p.samples[0], 0.5));
    }

    #[test]
    fn oversized_data_size_is_read_to_the_end() {
        let mut w = make(1, 1, 24_000, 16, &[], &i16s(&[1, 2, 3]));
        let n = w.len();
        w[n - 10..n - 6].copy_from_slice(&u32::MAX.to_le_bytes());
        w.push(7); // a part sample at the end is left out
        assert_eq!(decode(&w).unwrap().samples.len(), 3);
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(decode(b"").is_err());
        assert!(decode(b"not a wav file at all, just text").is_err());
        let w = make(1, 1, 24_000, 16, &[], &i16s(&[1, 2, 3]));
        assert!(decode(&w[..30]).is_err()); // cut inside the format block
        assert!(decode(&w[..36]).is_err()); // no data block
        assert!(decode(&make(2, 1, 24_000, 4, &[], &[0, 0])).is_err()); // ADPCM
        assert!(decode(&make(1, 0, 24_000, 16, &[], &[0, 0])).is_err()); // no channels
        // Data with no format block before it.
        let mut w = b"RIFF\0\0\0\0WAVEdata".to_vec();
        w.extend_from_slice(&2u32.to_le_bytes());
        w.extend_from_slice(&[0, 0]);
        assert!(decode(&w).is_err());
    }

    #[test]
    fn encode_round_trip() {
        let src = [0.0, 0.5, -0.5, 1.0, -1.0, 2.0, f32::NAN];
        let w = encode16(16_000, &src);
        assert_eq!(w.len(), 44 + src.len() * 2);
        let p = decode(&w).unwrap();
        assert_eq!(p.rate, 16_000);
        let want = [0.0, 0.5, -0.5, 1.0, -1.0, 1.0, 0.0];
        assert!(p.samples.iter().zip(want).all(|(a, b)| close(*a, b)), "{:?}", p.samples);
    }

    #[test]
    fn resample_length_and_ends() {
        let src: Vec<f32> = (0..24_000).map(|i| (i as f32 / 24_000.0) * 2.0 - 1.0).collect();
        let down = resample(&src, 24_000, 16_000);
        assert_eq!(down.len(), 16_000);
        assert_eq!(down[0], src[0]);
        assert!(close(*down.last().unwrap(), *src.last().unwrap()));
        let up = resample(&src[..100], 16_000, 48_000);
        assert_eq!(up.len(), 300);
        assert!(close(up[299], src[99]));
        // A straight line stays straight.
        assert!(up.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(resample(&[0.3], 22_050, 16_000), vec![0.3]);
        assert!(resample(&[], 22_050, 16_000).is_empty());
        assert_eq!(resample(&src[..10], 16_000, 16_000), src[..10].to_vec());
    }

    #[test]
    fn take_stops_at_the_cap() {
        let mut t = Take::new(10);
        assert_eq!(t.cap, 10 * MAX_SECONDS as usize);
        t.push(std::iter::repeat(0.1).take(t.cap - 5));
        assert!(!t.full());
        t.push([0.9f32; 20].into_iter());
        assert!(t.full());
        assert_eq!(t.samples.len(), t.cap);
        // Five minutes at 16 kHz fits the brain's 15 MB limit.
        assert!(44 + 2 * TRANSCRIBE_RATE as usize * MAX_SECONDS as usize <= 15 * 1024 * 1024);
    }

    #[test]
    fn meter_rises_and_falls() {
        let mut t = Take::new(16_000);
        t.push([0.2f32, -0.8, 0.1].into_iter());
        assert!(t.level() > 0.7 && t.level() <= 0.8);
        assert!(close(fall(0.8, 0.15), 0.4));
        assert!(fall(1.0, 3.0) < 0.001);
        assert!(fall(5.0, 0.0) <= 1.0);
    }

    #[test]
    fn s16le_keeps_a_split_sample() {
        let mut carry = None;
        let mut out = s16le(&mut carry, &[0x00, 0x40, 0x00]);
        assert_eq!(carry, Some(0x00));
        out.extend(s16le(&mut carry, &[0xC0]));
        assert_eq!(carry, None);
        assert_eq!(out, vec![0.5, -0.5]);
    }

    #[test]
    fn cheap_to_make_and_stop_without_a_device() {
        // Nothing opens until play or start, so these touch no device.
        let mut p = Player::new();
        assert!(!p.playing());
        p.stop();
        let mut r = Recorder::new();
        assert!(!r.recording());
        assert_eq!(r.level(), 0.0);
        assert!(r.stop().is_err());
        // A bad WAV is refused before any device or tool is tried.
        assert!(p.play(b"garbage").is_err());
    }
}
