// Bob's voice at work (cut-over): POST /api/transcribe, /api/talk/hear, /api/speak, /api/talk/say and
// /api/voice/sample. Hearing runs whisper-cli on the recording (stt.js viaWhisperCpp); speaking runs Piper (tts.js
// say) or the Kokoro or Chatterbox worker, one Python process per engine kept while Bob talks and stopped after ten
// quiet minutes (tts.js worker). The programs are started through `Outside` (runner.rs); what each is started with
// comes from voice.rs's plans, checked against Bob's in tests/voice_args.rs.
//
// The ways that are web calls (Bob's own ears, Ollama's hearing, an address in config.json, and Talk with Bob through
// xAI with Bob's own way taking over) are voice_talk.rs's; the ears themselves are engine/ears.rs's.

use crate::js::{self, get};
use crate::runner::{tail, Kid};
use crate::voice::{self, HearPlan, SayPlan};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// How long whisper-cli and Piper may run (Node's execFile and spawn timeouts).
const RUN: Duration = Duration::from_secs(60);
/// How long one sentence may take the worker, the first one loading its model too (tts.js sayPython).
const SAY_LIMIT: Duration = Duration::from_secs(15 * 60);
/// A recording longer than this is turned away (voice-routes.js).
const MAX_RECORDING: usize = 15_000_000;

/// The kept voice workers, by engine and program (tts.js workers).
pub struct Workers {
    map: Mutex<HashMap<String, Arc<Mutex<Worker>>>>,
    /// How long a worker is kept with nothing to say (Node: ten minutes).
    pub idle: Duration,
    reaper: std::sync::Once,
    /// Bob's own ears (hearing.js), stopped after the same ten quiet minutes, or at once when Gaming is on.
    pub ears: crate::engine::ears::Ears,
    /// The picture text reader (read_picture_text), stopped the same way.
    pub reader: crate::engine::reader::Reader,
    /// How long the ears may load (tests shorten it; Node: two minutes).
    pub ears_load_limit: Option<Duration>,
}

struct Worker {
    kid: Box<dyn Kid>,
    used: Instant,
}

impl Default for Workers {
    fn default() -> Self {
        Workers { map: Mutex::new(HashMap::new()), idle: Duration::from_secs(10 * 60), reaper: std::sync::Once::new(), ears: Default::default(), reader: Default::default(), ears_load_limit: None }
    }
}

impl Workers {
    /// Stops every worker that has had nothing to say for `idle`. Returns how many were stopped.
    pub fn tidy(&self) -> usize {
        self.ears.tidy(self.idle);
        self.reader.tidy(self.idle);
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let stale: Vec<String> = map.iter().filter(|(_, w)| w.try_lock().is_ok_and(|w| w.used.elapsed() >= self.idle)).map(|(k, _)| k.clone()).collect();
        for k in &stale {
            if let Some(w) = map.remove(k) {
                w.lock().unwrap_or_else(|e| e.into_inner()).kid.stop();
            }
        }
        stale.len()
    }

    /// tts.js stopVoices.
    pub fn stop_all(&self) {
        self.ears.stop();
        self.reader.stop();
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        for (_, w) in map.drain() {
            w.lock().unwrap_or_else(|e| e.into_inner()).kid.stop();
        }
    }

    pub fn count(&self) -> usize {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Looks every half minute for workers to stop, for as long as the brain lives.
    pub(crate) fn watch(self: &Arc<Self>) {
        let me: Weak<Workers> = Arc::downgrade(self);
        self.reaper.call_once(|| {
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(30));
                match me.upgrade() {
                    Some(w) => {
                        w.tidy();
                    }
                    None => break,
                }
            });
        });
    }
}

/// Bob's environment with the keys a program gets on top.
fn env_for(m: &Machine, more: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut e = m.env.clone();
    e.extend(more.iter().map(|(k, v)| (k.clone(), v.clone())));
    e
}

fn hex(n: usize) -> String {
    crate::agent::live::random_bytes(n.div_ceil(2)).iter().map(|b| format!("{b:02x}")).collect::<String>()[..n].to_string()
}

/// crypto.randomUUID's shape.
fn uuid() -> String {
    let h = hex(32);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// config.js unpackedDir: Bob's program files, outside app.asar.
pub(crate) fn unpacked(m: &Machine) -> PathBuf {
    let s = js::ps(&m.app_dir);
    let re = regex::Regex::new(r"app\.asar($|[\\/])").expect("a fixed pattern");
    PathBuf::from(re.replace(&s, "app.asar.unpacked$1").into_owned())
}

fn code_words(code: Option<i32>) -> String {
    code.map_or("null".into(), |c| c.to_string())
}

// ---------------------------------------------------------------- hearing

/// Why a recording wasn't heard: Node's error words.
#[derive(Debug, PartialEq)]
pub enum NotHeard {
    Failed(String),
}

/// stt.js transcribe.
pub fn transcribe(b: &Brain, cfg: &Value, wav: &[u8]) -> Result<String, NotHeard> {
    let m = &b.machine;
    let tmp = Path::new(&crate::files::tmp_dir(m)).join(format!("bob-{}.wav", uuid()));
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    match voice::hear_plan(cfg, m, wav, &js::ps(&tmp), cpus).map_err(NotHeard::Failed)? {
        HearPlan::Whisper(cmd) => {
            if let Err(e) = std::fs::write(&tmp, wav) {
                return Err(NotHeard::Failed(format!("{e}")));
            }
            let ran = b.outside.start(&cmd.exe, &cmd.args, &env_for(m, &cmd.env), b"", RUN);
            let _ = std::fs::remove_file(&tmp);
            let failed = |why: String| NotHeard::Failed(format!("Couldn't transcribe that (whisper.cpp: {why})"));
            let ran = ran.map_err(failed)?;
            if ran.code != Some(0) {
                let line = std::iter::once(cmd.exe.clone()).chain(cmd.args.iter().cloned()).collect::<Vec<_>>().join(" ");
                return Err(failed(format!("Command failed: {line}\n{}", String::from_utf8_lossy(&ran.stderr))));
            }
            if ran.stdout.len() > 1_000_000 {
                return Err(failed("stdout maxBuffer length exceeded".into()));
            }
            Ok(voice::whisper_words(&String::from_utf8_lossy(&ran.stdout)))
        }
        HearPlan::Web(ask) => crate::voice_talk::web_hear(b.fetch.as_ref(), &ask, wav).map_err(NotHeard::Failed),
        HearPlan::Ears { model, language } => crate::voice_talk::ears_hear(b, cfg, &model, &language, wav).map_err(NotHeard::Failed),
    }
}

fn heard_reply(r: Result<String, NotHeard>) -> Reply {
    match r {
        Ok(text) => Reply::ok(json!({ "text": text })),
        Err(NotHeard::Failed(e)) => Reply::err(502, &e),
    }
}

/// POST /api/transcribe: a recording in, the words heard out.
pub fn post_transcribe(b: &Brain, c: &Call) -> Reply {
    if c.raw.len() > MAX_RECORDING {
        return Reply::err(413, "Recording too long.");
    }
    heard_reply(transcribe(b, &b.cfg(), &c.raw))
}

/// POST /api/talk/hear: one hearing for Talk with Bob (talk.js withFallback): xAI when it is picked and a key is
/// saved, Bob's own way when not, or when xAI fails (then "fellBack" says so).
pub fn post_talk_hear(b: &Brain, c: &Call) -> Reply {
    if c.raw.len() > MAX_RECORDING {
        return Reply::err(413, "Recording too long.");
    }
    let cfg = b.cfg();
    let mut fell_back = false;
    if let Some(key) = crate::voice_talk::xai_way(b, &cfg) {
        match crate::voice_talk::xai_hear(b, &cfg, &key, &c.raw) {
            Ok(text) => return Reply::ok(json!({ "text": text, "way": "xai", "fellBack": false })),
            Err(_) => fell_back = true,
        }
    }
    match transcribe(b, &cfg, &c.raw) {
        Ok(text) => Reply::ok(json!({ "text": text, "way": "own", "fellBack": fell_back })),
        Err(NotHeard::Failed(e)) => Reply::err(502, &e),
    }
}

// ---------------------------------------------------------------- speaking

/// tts.js say: the words read aloud, as a WAV.
pub fn say(b: &Brain, cfg: &Value, text: &str, voice_id: &str) -> Result<Vec<u8>, String> {
    let m = &b.machine;
    let out = Path::new(&crate::files::tmp_dir(m)).join(format!("bob-say-{}.wav", hex(8)));
    let out_s = js::ps(&out);
    match voice::say_plan(cfg, m, text, voice_id, &out_s, &hex(8), &unpacked(m))? {
        SayPlan::Piper(cmd) => {
            let ran = b.outside.start(&cmd.exe, &cmd.args, &env_for(m, &cmd.env), cmd.stdin.as_bytes(), RUN).map_err(|e| format!("Couldn't start Piper ({e})."))?;
            if ran.code != Some(0) || !out.exists() {
                let _ = std::fs::remove_file(&out);
                let err = tail(&String::from_utf8_lossy(&ran.stderr), 1500);
                return Err(format!("Piper failed (code {}): {}", code_words(ran.code), tail(&err, 300)));
            }
            let wav = std::fs::read(&out).map_err(|e| format!("{e}"));
            let _ = std::fs::remove_file(&out);
            wav
        }
        SayPlan::Worker { cmd, job } => {
            let engine = js::string(job.get("engine"));
            let r = ask_worker(b, &engine, &cmd, &job, &out);
            let _ = std::fs::remove_file(&out); // also when the voice fails, so no sound file is left behind
            r
        }
    }
}

/// One job for the kept worker: started when there is none (or it has ended), the job line sent, and its answer
/// ("OK <id>" or "ERR <id> <why>") waited for.
fn ask_worker(b: &Brain, engine: &str, cmd: &voice::Cmd, job: &Value, out: &Path) -> Result<Vec<u8>, String> {
    let key = format!("{engine}:{}", cmd.exe);
    let w = {
        let mut map = b.voices.map.lock().unwrap_or_else(|e| e.into_inner());
        let alive = map.get(&key).is_some_and(|w| w.lock().unwrap_or_else(|e| e.into_inner()).kid.ended().is_none());
        if !alive {
            map.remove(&key);
            let kid = b.outside.keep(&cmd.exe, &cmd.args, &env_for(&b.machine, &cmd.env)).map_err(|e| format!("Couldn't start the {engine} voice ({e})."))?;
            map.insert(key.clone(), Arc::new(Mutex::new(Worker { kid, used: Instant::now() })));
            b.voices.watch();
        }
        map[&key].clone()
    };
    let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
    w.used = Instant::now();
    let id = js::string(job.get("id"));
    let stopped = |w: &mut Worker| {
        let code = w.kid.ended().flatten();
        let err = w.kid.err();
        let last: Vec<&str> = err.split('\n').filter(|l| !l.is_empty()).collect();
        format!("The {engine} voice stopped (code {}). {}", code_words(code), last[last.len().saturating_sub(2)..].join(" ")).trim().to_string()
    };
    let gone = |b: &Brain| {
        b.voices.map.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
    };
    if !w.kid.send(&format!("{job}\n")) {
        let why = stopped(&mut w);
        gone(b);
        return Err(why);
    }
    let re = regex::Regex::new(r"^(OK|ERR) (\S+) ?(.*)$").expect("a fixed pattern");
    let began = Instant::now();
    loop {
        let left = SAY_LIMIT.saturating_sub(began.elapsed());
        if left.is_zero() {
            return Err("The voice took too long.".into());
        }
        match w.kid.line(left.min(Duration::from_millis(500))) {
            Some(line) => {
                let line = js::trim(&line).to_string();
                let Some(cap) = re.captures(&line) else { continue };
                if cap[2] != *id {
                    continue;
                }
                w.used = Instant::now();
                if &cap[1] == "OK" {
                    return std::fs::read(out).map_err(|e| format!("{e}"));
                }
                return Err(if cap[3].is_empty() { "The voice failed.".into() } else { cap[3].to_string() });
            }
            None => {
                if w.kid.ended().is_some() {
                    let why = stopped(&mut w);
                    gone(b);
                    return Err(why);
                }
            }
        }
    }
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or(json!({}))
}

/// POST /api/speak: a reply read aloud, in another Bob's own voice when "A voice per Bob" is on.
pub fn post_speak(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = b.cfg();
    let voice_id = voice::net_voice_for(&cfg, &js::string_or_empty(get(&bd, "bob")));
    match say(b, &cfg, &js::string_or_empty(get(&bd, "text")), &voice_id) {
        Ok(wav) => Reply::bytes(200, "audio/wav", wav),
        Err(e) => Reply::err(409, &e),
    }
}

/// POST /api/talk/say: one saying for Talk with Bob, in xAI's voice when it is picked and a key is saved, else (or
/// when xAI fails) in Bob's own; the x-bob-way and x-bob-fell-back headers say which.
pub fn post_talk_say(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let text = js::string_or_empty(get(&body(c), "text"));
    let mut fell_back = false;
    if let Some(key) = crate::voice_talk::xai_way(b, &cfg) {
        match crate::voice_talk::xai_say(b, &cfg, &key, &text) {
            Ok(wav) => return Reply::bytes(200, "audio/wav", wav).header("x-bob-way", "xai"),
            Err(_) => fell_back = true,
        }
    }
    match say(b, &cfg, &text, "") {
        Ok(wav) if fell_back => Reply::bytes(200, "audio/wav", wav).header("x-bob-way", "own").header("x-bob-fell-back", "1"),
        Ok(wav) => Reply::bytes(200, "audio/wav", wav).header("x-bob-way", "own"),
        Err(e) => Reply::err(409, &e),
    }
}

/// POST /api/voice/sample: a voice's sample, saved, shipped with Bob, made now with the engine here, or where to
/// hear it online.
pub fn post_voice_sample(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let (engine, voice_id) = (js::string_or_empty(get(&bd, "engine")), js::string_or_empty(get(&bd, "voice")));
    let cfg = b.cfg();
    let m = &b.machine;
    let send_file = |f: &str| match std::fs::read(f) {
        Ok(bytes) => {
            let ext = Path::new(f).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
            let t = crate::files::type_for(&ext);
            Reply::bytes(200, if t.is_empty() { "audio/wav" } else { t }, bytes)
        }
        Err(_) => Reply::err(409, &format!("ENOENT: no such file or directory, open '{f}'")),
    };
    match voice::sample_found(&cfg, m, &engine, &voice_id) {
        Err(e) => Reply::err(409, &e),
        Ok(Some(found)) => match found.get("file").and_then(Value::as_str) {
            Some(f) => send_file(f),
            None => Reply::ok(found),
        },
        Ok(None) => {
            let list = voice::voice_list(&cfg, m);
            let Some(v) = list.iter().find(|x| x["engine"] == engine.as_str() && x["voice"] == voice_id.as_str()) else { return Reply::err(409, "No such voice.") };
            let mut with = cfg.clone();
            with["tts"] = voice::sample_tts(&cfg, v);
            let cached = voice::cache_file(&cfg, &engine, &voice_id);
            let made = say(b, &with, voice::SAMPLE_LINE, "").and_then(|wav| {
                let part = PathBuf::from(format!("{}.part", js::ps(&cached)));
                std::fs::create_dir_all(voice::cache_dir(&cfg)).and_then(|_| std::fs::write(&part, wav)).and_then(|_| std::fs::rename(&part, &cached)).map_err(|e| format!("{e}"))
            });
            match made {
                Ok(()) => send_file(&js::ps(&cached)),
                Err(e) => Reply::err(409, &e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::{Outside, WebReply};
    use crate::runner::Ran;
    use std::collections::VecDeque;

    /// A fake worker: answers each job line with the line `answer` makes of its id, writing the sound file first.
    struct FakeKid {
        sent: Arc<Mutex<Vec<String>>>,
        answer: fn(&Value) -> Option<String>,
        queue: VecDeque<String>,
        ended: Option<Option<i32>>,
    }
    impl Kid for FakeKid {
        fn send(&mut self, text: &str) -> bool {
            if self.ended.is_some() {
                return false;
            }
            self.sent.lock().unwrap().push(text.to_string());
            let job: Value = serde_json::from_str(text.trim()).unwrap();
            match (self.answer)(&job) {
                Some(line) => {
                    if line.starts_with("OK") {
                        std::fs::write(js::string(job.get("out")), b"RIFF made-up sound").unwrap();
                    }
                    self.queue.push_back("loading the model".into());
                    self.queue.push_back("OK someone-else".into());
                    self.queue.push_back(line);
                }
                None => self.ended = Some(Some(3)),
            }
            true
        }
        fn line(&mut self, _wait: Duration) -> Option<String> {
            self.queue.pop_front()
        }
        fn ended(&mut self) -> Option<Option<i32>> {
            self.ended
        }
        fn err(&self) -> String {
            "line one\n\nTraceback\nOut of memory\n".into()
        }
        fn log(&self) -> String {
            String::new()
        }
        fn pid(&self) -> u32 {
            1
        }
        fn stop(&mut self) {
            self.ended = Some(None);
        }
    }

    /// A program the fake started: its file, arguments and input.
    type Started = (String, Vec<String>, Vec<u8>);

    struct Fake {
        started: Mutex<Vec<Started>>,
        kept: Mutex<usize>,
        sent: Arc<Mutex<Vec<String>>>,
        ran: fn(&[String]) -> Result<Ran, String>,
        answer: fn(&Value) -> Option<String>,
    }
    impl Outside for Fake {
        fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
            None
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
            Err("no web in tests".into())
        }
        fn start(&self, exe: &str, args: &[String], _env: &BTreeMap<String, String>, input: &[u8], _t: Duration) -> Result<Ran, String> {
            self.started.lock().unwrap().push((exe.into(), args.to_vec(), input.to_vec()));
            (self.ran)(args)
        }
        fn keep(&self, exe: &str, _args: &[String], _env: &BTreeMap<String, String>) -> Result<Box<dyn Kid>, String> {
            if exe.contains("missing") {
                return Err(format!("spawn {exe} ENOENT"));
            }
            *self.kept.lock().unwrap() += 1;
            Ok(Box::new(FakeKid { sent: self.sent.clone(), answer: self.answer, queue: VecDeque::new(), ended: None }))
        }
    }

    fn fake(ran: fn(&[String]) -> Result<Ran, String>, answer: fn(&Value) -> Option<String>) -> Arc<Fake> {
        Arc::new(Fake { started: Mutex::new(vec![]), kept: Mutex::new(0), sent: Arc::new(Mutex::new(vec![])), ran, answer })
    }

    /// A home with made-up voice and hearing files; `settings` goes in config.json, with "<R>" in a text standing
    /// for the home's root folder.
    fn brain(tag: &str, settings: Value, outside: Arc<Fake>) -> (Brain, PathBuf) {
        let root = std::env::temp_dir().join(format!("ls-voice-run-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join("inn").join("bob")).unwrap();
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        for f in ["voice.onnx", "voice.onnx.json", "piper.bin", "kokoro.onnx", "voices.bin", "ggml-base.bin"] {
            std::fs::write(root.join(f), b"made-up").unwrap();
        }
        fn fill(v: &mut Value, root: &Path) {
            match v {
                Value::String(s) if s.starts_with("<R>/") => *s = js::ps(&root.join(&s[4..])),
                Value::Object(o) => o.values_mut().for_each(|x| fill(x, root)),
                _ => {}
            }
        }
        let mut s = settings;
        fill(&mut s, &root);
        std::fs::write(root.join("config.json"), s.to_string()).unwrap();
        let h = crate::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(js::ps(&root.join("config.json"))),
            "BOB_AGENT_DIR" => Some(js::ps(&home)),
            _ => None,
        })
        .unwrap();
        let mut m = Machine::test();
        m.platform = "linux".into();
        m.env.insert("TMPDIR".into(), js::ps(&root.join("tmp")));
        let mut b = Brain::with_machine(h, m);
        b.outside = outside;
        (b, root)
    }

    fn ok_run(args: &[String]) -> Result<Ran, String> {
        // Piper: write the file named after --output_file; whisper-cli: print the words.
        if let Some(i) = args.iter().position(|a| a == "--output_file") {
            std::fs::write(&args[i + 1], b"RIFF piper sound").unwrap();
            return Ok(Ran { code: Some(0), ..Default::default() });
        }
        Ok(Ran { code: Some(0), stdout: b"[00:00.000 --> 00:01.000]  \"Hello there.\"\n".to_vec(), stderr: vec![] })
    }

    #[test]
    fn whisper_hears_a_recording_and_leaves_no_file() {
        let f = fake(ok_run, |_| None);
        let (b, root) = brain("hear", json!({ "stt": { "provider": "whispercpp", "model": "<R>/ggml-base.bin", "exe": "<R>/whisper-cli", "threads": 3 } }), f.clone());
        let c = Call { raw: b"RIFF made-up recording".to_vec(), ..Call::post("/api/transcribe", json!({})) };
        let r = post_transcribe(&b, &c);
        assert_eq!((r.status, r.body.clone()), (200, json!({ "text": "Hello there." })));
        let (exe, args, _) = f.started.lock().unwrap()[0].clone();
        assert_eq!(exe, js::ps(&root.join("whisper-cli")));
        assert_eq!(args[..2], ["-m".to_string(), js::ps(&root.join("ggml-base.bin"))]);
        assert!(args.contains(&"-ng".to_string()) && args.windows(2).any(|w| w == ["-t", "3"]));
        assert_eq!(std::fs::read_dir(root.join("tmp")).unwrap().count(), 0, "the recording's copy is gone");
        let r = post_talk_hear(&b, &c);
        assert_eq!(r.body, json!({ "text": "Hello there.", "way": "own", "fellBack": false }));
        let big = Call { raw: vec![0; MAX_RECORDING + 1], ..c };
        assert_eq!(post_transcribe(&b, &big).status, 413);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn whisper_failing_says_so_in_nodes_words() {
        let f = fake(|_| Ok(Ran { code: Some(2), stdout: vec![], stderr: b"bad model".to_vec() }), |_| None);
        let (b, root) = brain("hear-fail", json!({ "stt": { "provider": "whispercpp", "model": "<R>/ggml-base.bin", "exe": "<R>/whisper-cli", "threads": 1, "gpu": true } }), f);
        let r = post_transcribe(&b, &Call { raw: b"x".to_vec(), ..Call::post("/api/transcribe", json!({})) });
        let words = format!("Couldn't transcribe that (whisper.cpp: Command failed: {} -m {} -f ", js::ps(&root.join("whisper-cli")), js::ps(&root.join("ggml-base.bin")));
        assert_eq!(r.status, 502);
        let e = r.body["error"].as_str().unwrap();
        assert!(e.starts_with(&words) && e.ends_with(" -l en -nt -np -t 1\nbad model)"), "{e}");
        let f = fake(|_| Err("spawn /x ENOENT".into()), |_| None);
        let (b, root2) = brain("hear-none", json!({ "stt": { "provider": "whispercpp" } }), f);
        let r = post_transcribe(&b, &Call { raw: b"x".to_vec(), ..Call::post("/api/transcribe", json!({})) });
        assert_eq!((r.status, r.body["error"].as_str().unwrap()), (502, voice::NO_EARS));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&root2);
    }

    #[test]
    fn piper_reads_a_reply_aloud() {
        let f = fake(ok_run, |_| None);
        let (b, root) = brain("piper", json!({ "tts": { "provider": "piper", "exe": "<R>/piper.bin", "model": "<R>/voice.onnx", "speed": 2 } }), f.clone());
        let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": "Hello **there**, see https://example.org" })));
        assert_eq!((r.status, r.content_type()), (200, "audio/wav"));
        assert_eq!(r.body_bytes(), b"RIFF piper sound".to_vec());
        let (_, args, input) = f.started.lock().unwrap()[0].clone();
        assert_eq!(String::from_utf8(input).unwrap(), "Hello there, see a link\n");
        assert!(args.windows(2).any(|w| w == ["--length_scale", "0.5"]));
        let r = post_talk_say(&b, &Call::post("/api/talk/say", json!({ "text": "Hi" })));
        assert_eq!(r.raw.as_ref().unwrap().headers.iter().find(|(k, _)| k == "x-bob-way").map(|(_, v)| v.as_str()), Some("own"));
        assert_eq!(std::fs::read_dir(root.join("tmp")).unwrap().count(), 0);
        let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": " *_# " })));
        assert_eq!((r.status, r.body["error"].as_str().unwrap()), (409, "Nothing to say."));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn piper_failing_gives_its_code_and_last_words() {
        let f = fake(|_| Ok(Ran { code: None, stdout: vec![], stderr: b"model broken".to_vec() }), |_| None);
        let (b, root) = brain("piper-fail", json!({ "tts": { "provider": "piper", "exe": "<R>/piper.bin", "model": "<R>/voice.onnx" } }), f);
        let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": "Hi" })));
        assert_eq!((r.status, r.body["error"].as_str().unwrap()), (409, "Piper failed (code null): model broken"));
        let f = fake(|_| Err("spawn /p EACCES".into()), |_| None);
        let (b, root2) = brain("piper-start", json!({ "tts": { "provider": "piper", "exe": "<R>/piper.bin", "model": "<R>/voice.onnx" } }), f);
        let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": "Hi" })));
        assert_eq!(r.body["error"].as_str().unwrap(), "Couldn't start Piper (spawn /p EACCES).");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&root2);
    }

    fn kokoro(tag: &str, f: Arc<Fake>, python: &str) -> (Brain, PathBuf) {
        let s = json!({ "tts": { "provider": "kokoro", "model": "<R>/kokoro.onnx", "voices": "<R>/voices.bin", "voice": "bm_george" }, "audio": { "voicePython": { "kokoro": python } } });
        brain(tag, s, f)
    }

    #[test]
    fn the_kokoro_worker_is_kept_and_answers_by_job() {
        let f = fake(ok_run, |job| Some(format!("OK {}", js::string(job.get("id")))));
        let (b, root) = kokoro("kokoro", f.clone(), "/made/up/python");
        for _ in 0..2 {
            let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": "Hello" })));
            assert_eq!((r.status, r.body_bytes()), (200, b"RIFF made-up sound".to_vec()));
        }
        assert_eq!(*f.kept.lock().unwrap(), 1, "one worker, kept between sayings");
        let job: Value = serde_json::from_str(f.sent.lock().unwrap()[0].trim()).unwrap();
        assert_eq!((job["engine"].as_str(), job["text"].as_str(), job["voice"].as_str()), (Some("kokoro"), Some("Hello"), Some("bm_george")));
        assert_eq!(std::fs::read_dir(root.join("tmp")).unwrap().count(), 0);
        assert_eq!(b.voices.tidy(), 0, "a worker just used is kept");
        let idle = Workers { idle: Duration::ZERO, ..Default::default() };
        let b2 = Brain { voices: Arc::new(idle), ..b };
        post_speak(&b2, &Call::post("/api/speak", json!({ "text": "Hello" })));
        assert_eq!((b2.voices.tidy(), b2.voices.count()), (1, 0), "a quiet worker is stopped");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_worker_that_fails_or_stops_says_why() {
        let f = fake(ok_run, |job| Some(format!("ERR {} Voice file damaged", js::string(job.get("id")))));
        let (b, root) = kokoro("kokoro-err", f, "/made/up/python");
        let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": "Hello" })));
        assert_eq!((r.status, r.body["error"].as_str().unwrap()), (409, "Voice file damaged"));
        let f = fake(ok_run, |_| None);
        let (b, root2) = kokoro("kokoro-stop", f, "/made/up/python");
        let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": "Hello" })));
        assert_eq!(r.body["error"].as_str().unwrap(), "The kokoro voice stopped (code 3). Traceback Out of memory");
        assert_eq!(b.voices.count(), 0, "a stopped worker is forgotten");
        let f = fake(ok_run, |_| None);
        let (b, root3) = kokoro("kokoro-missing", f, "/missing/python");
        let r = post_speak(&b, &Call::post("/api/speak", json!({ "text": "Hello" })));
        assert_eq!(r.body["error"].as_str().unwrap(), "Couldn't start the kokoro voice (spawn /missing/python ENOENT).");
        for d in [root, root2, root3] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn the_app_folder_inside_asar_is_the_unpacked_one() {
        let mut m = Machine::test();
        m.app_dir = PathBuf::from("/opt/Bob/resources/app.asar");
        assert_eq!(js::ps(&unpacked(&m)), "/opt/Bob/resources/app.asar.unpacked");
        m.app_dir = PathBuf::from("/opt/Bob/app");
        assert_eq!(js::ps(&unpacked(&m)), "/opt/Bob/app");
    }
}
